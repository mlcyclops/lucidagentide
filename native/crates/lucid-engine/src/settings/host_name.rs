// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `os.hostname()`.

/// The name of this machine, empty when the system does not say it.
#[cfg(unix)]
pub(super) fn host_name() -> String {
    rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned()
}

/// The name of this machine, empty when the system does not say it.
#[cfg(windows)]
pub(super) fn host_name() -> String {
    use windows_sys::Win32::System::SystemInformation::{
        ComputerNameDnsHostname, GetComputerNameExW,
    };
    let mut name = [0_u16; 256];
    let mut len = 256;
    // SAFETY: `len` is the length of the buffer and becomes that of the name in it.
    let done =
        unsafe { GetComputerNameExW(ComputerNameDnsHostname, name.as_mut_ptr(), &raw mut len) };
    let len = usize::try_from(len).unwrap_or(0);
    if done == 0 {
        return String::new();
    }
    String::from_utf16_lossy(name.get(..len).unwrap_or_default())
}
