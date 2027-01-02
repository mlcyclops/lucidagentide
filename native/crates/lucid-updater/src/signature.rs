// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The embedded Authenticode signature of a Windows program.

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::AsRawHandle as _;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{
    CERT_E_REVOCATION_FAILURE, CRYPT_E_NO_REVOCATION_CHECK, CRYPT_E_REVOCATION_OFFLINE, HANDLE,
    INVALID_HANDLE_VALUE, TRUST_E_NOSIGNATURE, TRUST_E_SUBJECT_FORM_UNKNOWN,
};
use windows_sys::Win32::Security::Cryptography::{
    CERT_CONTEXT, CERT_NAME_RDN_TYPE, CERT_TRUST_IS_REVOKED, CERT_X500_NAME_STR, CertGetNameStringW,
};
use windows_sys::Win32::Security::WinTrust::{
    CRYPT_PROVIDER_SGNR, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_FILE_INFO,
    WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_REVOKE_WHOLECHAIN, WTD_STATEACTION_CLOSE,
    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain,
    WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData, WinVerifyTrust,
};

/// Who signed `path`: the full subject of the signing certificate. `Ok(None)` when the file carries no
/// signature at all.
///
/// The chain is checked for revocation; when no revocation server can be reached the check is skipped, though a
/// revocation Windows already knows about still fails. Catalog signatures are not looked at.
///
/// # Errors
///
/// One sentence, when there is a signature and it is not valid, or the file cannot be read.
pub(crate) fn signer(path: &Path) -> Result<Option<String>, String> {
    let shown = path.display();
    // The open handle is what gets verified, and a file that cannot be read fails here with its own reason.
    let file = File::open(path).map_err(|error| format!("{shown} cannot be read: {error}."))?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();

    let mut checked = verify(&file, &wide, WTD_REVOKE_WHOLECHAIN)?;
    if matches!(
        checked.status,
        CRYPT_E_REVOCATION_OFFLINE | CERT_E_REVOCATION_FAILURE | CRYPT_E_NO_REVOCATION_CHECK
    ) {
        // One unreachable server can be reported ahead of another certificate's known revocation.
        if checked.revoked {
            return Err(format!(
                "The signature of {shown} is not valid: a certificate is revoked."
            ));
        }
        checked = verify(&file, &wide, WTD_REVOKE_NONE)?;
    }

    match checked.status {
        0 => match checked.subject {
            Some(subject) => Ok(Some(subject)),
            None => Err(format!(
                "The signature of {shown} is valid but its signer cannot be named."
            )),
        },
        TRUST_E_SUBJECT_FORM_UNKNOWN => Ok(None),
        // The same status covers a signature that is there and cannot be decoded; the last error tells them apart.
        TRUST_E_NOSIGNATURE
            if matches!(
                checked.last_error,
                TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN
            ) =>
        {
            Ok(None)
        }
        status => Err(format!(
            "The signature of {shown} is not valid (status 0x{status:08X}, error 0x{:08X}).",
            checked.last_error
        )),
    }
}

/// What one `WinVerifyTrust` run found.
struct Checked {
    status: i32,
    /// The thread's last error right after the run.
    last_error: i32,
    /// The chain that was built holds a revoked certificate.
    revoked: bool,
    subject: Option<String>,
}

/// Verifies the open `file` (`wide` is its NUL-terminated path) and closes the verification state again.
fn verify(file: &File, wide: &[u16], revocation: u32) -> Result<Checked, String> {
    let too_big = |_| "A WinTrust structure does not fit its size field.".to_owned();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: u32::try_from(size_of::<WINTRUST_FILE_INFO>()).map_err(too_big)?,
        pcwszFilePath: wide.as_ptr(),
        hFile: file.as_raw_handle(),
        pgKnownSubject: ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: u32::try_from(size_of::<WINTRUST_DATA>()).map_err(too_big)?,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: revocation,
        dwUnionChoice: WTD_CHOICE_FILE,
        dwStateAction: WTD_STATEACTION_VERIFY,
        ..WINTRUST_DATA::default()
    };
    data.Anonymous.pFile = &raw mut info;
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;

    // SAFETY: `action` and `data` are live, initialized and of the types this action takes; `data` points to `info`,
    // whose path and handle are borrowed from arguments that outlive this function. No UI is asked for.
    let status = unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &raw mut action,
            ptr::from_mut(&mut data).cast(),
        )
    };
    // Read before any other call can overwrite it.
    let last_error = io::Error::last_os_error().raw_os_error().unwrap_or(0);

    let (revoked, subject) = inspect(data.hWVTStateData);

    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: the same live structures; this releases the state the call above made, and nothing read from it is
    // still borrowed.
    unsafe {
        WinVerifyTrust(
            INVALID_HANDLE_VALUE,
            &raw mut action,
            ptr::from_mut(&mut data).cast(),
        )
    };

    Ok(Checked {
        status,
        last_error,
        revoked,
        subject,
    })
}

/// From the state of a run that has not been closed yet: whether its chain holds a revoked certificate, and the
/// subject of the certificate that signed.
fn inspect(state: HANDLE) -> (bool, Option<String>) {
    // SAFETY: `state` is the state handle of a verification that is still open (or null, which gives null).
    let provider = unsafe { WTHelperProvDataFromStateData(state) };
    if provider.is_null() {
        return (false, None);
    }
    // SAFETY: `provider` is non-null provider data of the open state; index 0 is the primary signer.
    let signer: *mut CRYPT_PROVIDER_SGNR =
        unsafe { WTHelperGetProvSignerFromChain(provider, 0, 0, 0) };
    if signer.is_null() {
        return (false, None);
    }
    // SAFETY: a non-null signer points to a structure that lives as long as the state.
    let chain = unsafe { (*signer).pChainContext };
    // SAFETY: the chain context is null or lives as long as the state.
    let revoked = unsafe { chain.as_ref() }
        .is_some_and(|chain| chain.TrustStatus.dwErrorStatus & CERT_TRUST_IS_REVOKED != 0);
    // SAFETY: `signer` is non-null and of the open state; index 0 is the signing (leaf) certificate.
    let cert = unsafe { WTHelperGetProvCertFromChain(signer, 0) };
    // SAFETY: the result is null or points to a structure that lives as long as the state.
    let subject = unsafe { cert.as_ref() }.and_then(|cert| subject_of(cert.pCert));
    (revoked, subject)
}

/// The full X.500 subject of `cert`, which is null or a live certificate.
fn subject_of(cert: *const CERT_CONTEXT) -> Option<String> {
    if cert.is_null() {
        return None;
    }
    let format = CERT_X500_NAME_STR;
    let format = ptr::from_ref(&format).cast();
    // SAFETY: `cert` is live, `format` points to the u32 this name type takes, and a null buffer of length 0 only
    // asks for the length.
    let length =
        unsafe { CertGetNameStringW(cert, CERT_NAME_RDN_TYPE, 0, format, ptr::null_mut(), 0) };
    let mut name = vec![0_u16; usize::try_from(length).ok()?];
    // SAFETY: as above, and `name` holds exactly the `length` units the call may write.
    let written = unsafe {
        CertGetNameStringW(
            cert,
            CERT_NAME_RDN_TYPE,
            0,
            format,
            name.as_mut_ptr(),
            length,
        )
    };
    // The count includes the terminating NUL, so 1 is an empty name.
    let text = name.get(..usize::try_from(written).ok()?.checked_sub(1)?)?;
    (!text.is_empty()).then(|| String::from_utf16_lossy(text))
}

#[cfg(all(test, windows))]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::signer;

    /// A program with an embedded signature that GitHub's Windows runners carry.
    fn signed_program() -> PathBuf {
        [
            r"C:\Program Files\nodejs\node.exe",
            r"C:\Program Files\PowerShell\7\pwsh.exe",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .expect("node.exe or pwsh.exe is installed")
    }

    /// The offset of a byte in the middle of the first section, where the code is.
    fn code_offset(image: &[u8]) -> usize {
        let number = |at: usize, width: usize| {
            image[at..at + width]
                .iter()
                .rev()
                .fold(0_usize, |sum, byte| sum << 8 | usize::from(*byte))
        };
        let header = number(0x3C, 4);
        let section = header + 24 + number(header + 20, 2);
        number(section + 20, 4) + number(section + 16, 4) / 2
    }

    fn temporary(name: &str, contents: &[u8]) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("lucid-signature-{}-{name}", std::process::id()));
        fs::write(&path, contents).expect("the temporary directory is writable");
        path
    }

    #[test]
    fn an_unsigned_program_has_no_signer() {
        let own = std::env::current_exe().expect("the test knows its own path");
        assert_eq!(signer(&own), Ok(None));
    }

    #[test]
    fn a_signed_program_names_its_signer() {
        let subject = signer(&signed_program())
            .expect("the signature is valid")
            .expect("it is signed");
        assert!(subject.contains("CN="), "{subject}");
    }

    #[test]
    fn a_changed_byte_of_code_is_an_error() {
        let mut image = fs::read(signed_program()).expect("the signed program is readable");
        let at = code_offset(&image);
        image[at] ^= 1;
        let copy = temporary("tampered.exe", &image);
        let found = signer(&copy);
        fs::remove_file(&copy).expect("the copy can be removed");
        assert!(found.is_err(), "{found:?}");
    }

    #[test]
    fn a_text_file_is_never_signed() {
        let text = temporary("note.txt", b"not a program");
        let found = signer(&text);
        fs::remove_file(&text).expect("the file can be removed");
        assert!(!matches!(found, Ok(Some(_))), "{found:?}");
    }

    #[test]
    fn a_missing_file_is_an_error() {
        assert!(signer(&std::env::temp_dir().join("lucid-signature-no-such-file")).is_err());
    }
}
