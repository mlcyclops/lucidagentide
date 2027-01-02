// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where the operating system keeps the master key of a vault: DPAPI (Windows), the login Keychain (macOS)
//! and the Secret Service (Linux). The same records under the same names as the TypeScript engine's.
//!
//! The Keychain and the Secret Service are reached through `security` and `secret-tool`: a Keychain item is
//! bound to the program that made it, so another client would make macOS ask
//! the user.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::fips_crypto::wipe;
use crate::js;
use crate::vault_types::VaultKey;

const KEYCHAIN_SERVICE: &str = "LUCID Engine Vault";
const LIBSECRET_SERVICE: &str = "lucid-engine-vault";
/// Long enough for a user to answer an unlock prompt, shorter than a lock's stale age.
const TIMEOUT: Duration = Duration::from_secs(15);
const TIMED_OUT: &str = "timed out";
/// The same for a read that nobody waits for: the user may have to type a password first.
const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a caller waits for such a read.
const PATIENCE: Duration = Duration::from_secs(1);
/// Why there is no key while the store has not said whether it has one.
pub(super) const NOT_ANSWERED: &str = "The keyring has not answered yet";
/// Why a tool did not run.
const NOT_INSTALLED: &str = "not installed";
/// What `secret-tool` says in English where nothing on this machine keeps secrets: no session bus, or no program on it
/// that offers the Secret Service. Any other failure may be a keyring that refuses.
const NO_SERVICE: [&str; 4] = [
    "Cannot autolaunch D-Bus",
    "Cannot spawn a message bus",
    "Could not connect: No such file or directory",
    "org.freedesktop.secrets was not provided by any .service files",
];
/// More output than this is not an answer.
const MAX_OUTPUT: u64 = 64 * 1024;

/// Which key store holds the master key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring a fixed TS string union"
)]
pub enum VaultBackendKind {
    /// Windows, for the current user.
    Dpapi,
    /// The macOS login Keychain.
    Keychain,
    /// The Linux Secret Service.
    Libsecret,
}

impl VaultBackendKind {
    /// The name Settings and reports use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dpapi => "dpapi",
            Self::Keychain => "keychain",
            Self::Libsecret => "libsecret",
        }
    }
}

/// Why a master key is not in hand.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "every caller must tell these three apart"
)]
pub enum MasterMiss {
    /// There is no record: one may be created.
    Absent,
    /// This machine has no key store.
    Unavailable(String),
    /// A record may exist but was not read: never replace it.
    Unreadable(String),
}

impl MasterMiss {
    /// `absent`, `unavailable` or `unreadable`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Unavailable(_) => "unavailable",
            Self::Unreadable(_) => "unreadable",
        }
    }

    /// Whether the key store has not said yet whether it has the key.
    pub(super) fn is_silent(&self) -> bool {
        self.detail() == Some(NOT_ANSWERED)
    }

    pub(super) fn detail(&self) -> Option<&str> {
        match self {
            Self::Absent => None,
            Self::Unavailable(d) | Self::Unreadable(d) => {
                Some(d).filter(|d| !d.is_empty()).map(|d| &**d)
            }
        }
    }
}

/// Why `tool` gave no answer. Only a tool that is not there says that the machine has no key store.
fn failed(tool: &str, why: &str) -> MasterMiss {
    match why {
        NOT_INSTALLED => MasterMiss::Unavailable(format!("{tool}: {why}")),
        TIMED_OUT => MasterMiss::Unreadable(NOT_ANSWERED.to_owned()),
        _ => MasterMiss::Unreadable(format!("{tool}: {why}")),
    }
}

/// The master key, or why there is none.
pub type MasterRead = Result<VaultKey, MasterMiss>;

/// The operating system's record of one vault's master key. Calls may block for a user prompt.
pub trait OsKeyStore: Send + Sync {
    /// Which store this is.
    fn kind(&self) -> VaultBackendKind;
    /// Reads the record.
    ///
    /// # Errors
    /// [`MasterMiss`]. Only a store that is certain there is no record may answer [`MasterMiss::Absent`]:
    /// that answer lets a new key be made.
    fn read(&self) -> MasterRead;
    /// Creates the record; false when the store refused.
    fn create(&self, key: &VaultKey) -> bool;
}

/// A store that is asked in the background, so that a keyring that waits for its user holds nobody up. Until it has
/// answered, a record may exist: the key is unreadable, and none is made.
struct Background {
    store: Arc<dyn OsKeyStore>,
    asked: Arc<(Mutex<Asked>, Condvar)>,
    /// A store that says it is unavailable after this time has not answered.
    limit: Duration,
    patience: Duration,
}

#[derive(Default)]
struct Asked {
    /// Since when a read runs.
    since: Option<Instant>,
    answer: Option<MasterRead>,
}

impl Background {
    fn new(store: Arc<dyn OsKeyStore>) -> Self {
        Self {
            store,
            asked: Arc::default(),
            limit: BACKGROUND_TIMEOUT,
            patience: PATIENCE,
        }
    }

    /// Reads on a thread of its own. False when the system gives none.
    fn ask(&self) -> bool {
        let (store, asked, limit) = (Arc::clone(&self.store), Arc::clone(&self.asked), self.limit);
        let run = move || {
            let began = Instant::now();
            let read = match store.read() {
                Err(MasterMiss::Unavailable(_)) if began.elapsed() >= limit => {
                    Err(MasterMiss::Unreadable(NOT_ANSWERED.to_owned()))
                }
                read => read,
            };
            let mut state = asked.0.lock().unwrap_or_else(PoisonError::into_inner);
            *state = Asked {
                since: None,
                answer: Some(read),
            };
            asked.1.notify_all();
        };
        thread::Builder::new().spawn(run).is_ok()
    }
}

impl OsKeyStore for Background {
    fn kind(&self) -> VaultBackendKind {
        self.store.kind()
    }

    fn read(&self) -> MasterRead {
        let (state, answered) = &*self.asked;
        let mut asked = state.lock().unwrap_or_else(PoisonError::into_inner);
        if asked.answer.is_none() && asked.since.is_none() {
            if !self.ask() {
                return self.store.read();
            }
            asked.since = Some(Instant::now());
        }
        let waited = asked.since.map_or(self.patience, |since| since.elapsed());
        let left = self.patience.saturating_sub(waited);
        let (mut asked, _) = answered
            .wait_timeout_while(asked, left, |asked| asked.answer.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        let answer = asked.answer.take();
        answer.unwrap_or_else(|| Err(MasterMiss::Unreadable(NOT_ANSWERED.to_owned())))
    }

    fn create(&self, key: &VaultKey) -> bool {
        self.store.create(key)
    }
}

/// The store of this platform for the vault in `dir`, asked in the background, `None` where there is none. `account` names the record.
#[cfg_attr(
    windows,
    expect(clippy::unnecessary_wraps, reason = "other platforms may have none")
)]
pub(super) fn system_store(dir: &Path, account: &str) -> Option<Box<dyn OsKeyStore>> {
    #[cfg(windows)]
    {
        let _ = account;
        Some(Box::new(Background::new(Arc::new(DpapiStore {
            file: dir.join("master.dpapi"),
        }))))
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        if cfg!(target_os = "macos") {
            let security = PathBuf::from("/usr/bin/security");
            return security.exists().then(|| -> Box<dyn OsKeyStore> {
                let mut store = KeychainStore::new(security, account.to_owned());
                store.timeout = BACKGROUND_TIMEOUT;
                Box::new(Background::new(Arc::new(store)))
            });
        }
        if cfg!(target_os = "linux") {
            let host = crate::secret_fallback::HostEnv::current();
            let path = lucid_base::exe_path::env_value(&host.env, "PATH").unwrap_or_default();
            let mut store = LibsecretStore::on_path(path, account.to_owned());
            store.timeout = BACKGROUND_TIMEOUT;
            return Some(Box::new(Background::new(Arc::new(store))));
        }
        None
    }
}

// ---- running a tool ----

struct Output {
    /// `None` when a signal ended it.
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

impl Drop for Output {
    fn drop(&mut self) {
        wipe(&mut self.stdout);
    }
}

/// Ends the child however `run` returns.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        // Both fail harmlessly when it already ended.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Reads a pipe on its own thread; more than [`MAX_OUTPUT`] reads as nothing.
fn collect(pipe: Option<impl Read + Send + 'static>) -> Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    // A thread the OS refuses drops the sender: that reads as no output below.
    let _ = thread::Builder::new().spawn(move || {
        let mut out = Vec::new();
        if let Some(pipe) = pipe
            && pipe.take(MAX_OUTPUT + 1).read_to_end(&mut out).is_ok()
            && u64::try_from(out.len()).is_ok_and(|n| n <= MAX_OUTPUT)
        {
            // The receiver is gone when the caller gave up.
            let _ = send.send(out);
        }
    });
    receive
}

/// Runs a tool with `input` on its standard input. The error never holds the input or the output.
fn run(program: &Path, args: &[&str], input: &[u8], timeout: Duration) -> Result<Output, String> {
    if !program.is_absolute() {
        return Err(NOT_INSTALLED.to_owned());
    }
    let deadline = Instant::now() + timeout;
    let mut child = Command::new(program)
        .args(args.iter().map(OsStr::new))
        // `NO_SERVICE` is English.
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map(Reaped)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => NOT_INSTALLED.to_owned(),
            _ => e.to_string(),
        })?;
    if let Some(mut stdin) = child.0.stdin.take() {
        // Far smaller than a pipe holds, so this cannot block. A tool that does not read it is judged by
        // its exit code. Dropping the pipe ends the input.
        let _ = stdin.write_all(input);
    }
    let stdout = collect(child.0.stdout.take());
    let stderr = collect(child.0.stderr.take());
    let left = || deadline.saturating_duration_since(Instant::now());
    let status = loop {
        match child.0.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if left().is_zero() => return Err(TIMED_OUT.to_owned()),
            None => thread::sleep(Duration::from_millis(5)),
        }
    };
    let no_output = |_| "its output could not be read".to_owned();
    Ok(Output {
        code: status.code(),
        stdout: stdout.recv_timeout(left()).map_err(no_output)?,
        stderr: {
            let raw = stderr.recv_timeout(left()).map_err(no_output)?;
            String::from_utf8_lossy(&raw)
                .trim()
                .chars()
                .take(200)
                .collect()
        },
    })
}

fn code_text(code: Option<i32>) -> String {
    code.map_or_else(|| "on a signal".to_owned(), |c| c.to_string())
}

/// A stored key: base64 of 32 bytes.
fn decode_key(stdout: &[u8]) -> MasterRead {
    let malformed = || MasterMiss::Unreadable("the stored master key is malformed".to_owned());
    let text = std::str::from_utf8(stdout).map_err(|_| malformed())?;
    let mut bytes = js::from_base64(text.trim()).ok_or_else(malformed)?;
    let key = <[u8; 32]>::try_from(&bytes[..]).map(VaultKey::from);
    wipe(&mut bytes);
    key.map_err(|_| malformed())
}

fn has_text(bytes: &[u8]) -> bool {
    bytes.iter().any(|b| !b.is_ascii_whitespace())
}

// ---- macOS ----

/// The Keychain through `/usr/bin/security`.
#[derive(Debug)]
pub struct KeychainStore {
    program: PathBuf,
    account: String,
    timeout: Duration,
}

impl KeychainStore {
    /// `program` is the absolute path of `security`.
    pub fn new(program: PathBuf, account: String) -> Self {
        KeychainStore {
            program,
            account,
            timeout: TIMEOUT,
        }
    }
}

impl OsKeyStore for KeychainStore {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Keychain
    }

    fn read(&self) -> MasterRead {
        let args = [
            "find-generic-password",
            "-s",
            KEYCHAIN_SERVICE,
            "-a",
            &self.account,
            "-w",
        ];
        let out =
            run(&self.program, &args, b"", self.timeout).map_err(|e| failed("security", &e))?;
        match out.code {
            Some(0) => decode_key(&out.stdout),
            // errSecItemNotFound
            Some(44) => Err(MasterMiss::Absent),
            code => Err(MasterMiss::Unreadable(format!(
                "security exited {}: {}",
                code_text(code),
                out.stderr
            ))),
        }
    }

    fn create(&self, key: &VaultKey) -> bool {
        // On standard input: other processes can read an argument list. One command, then the end of input.
        let mut encoded = js::to_base64(key.expose());
        let mut line = format!(
            "add-generic-password -s \"{KEYCHAIN_SERVICE}\" -a \"{}\" -l \"{KEYCHAIN_SERVICE}\" -w \"{encoded}\"\n",
            self.account
        )
        .into_bytes();
        let done = run(&self.program, &["-i"], &line, self.timeout.min(TIMEOUT));
        wipe(&mut line);
        wipe(&mut std::mem::take(&mut encoded).into_bytes());
        done.is_ok_and(|o| o.code == Some(0))
    }
}

// ---- Linux ----

/// Where `path` has `secret-tool`; empty, which is never run, when it has none.
fn secret_tool_on(path: &str) -> PathBuf {
    let env = HashMap::from([("PATH".to_owned(), path.to_owned())]);
    let found = lucid_base::exe_path::program_path(
        "secret-tool",
        &env,
        "linux",
        lucid_base::exe_path::is_executable,
    );
    found.map_or_else(PathBuf::new, PathBuf::from)
}

/// The Secret Service through `secret-tool`.
#[derive(Debug)]
pub struct LibsecretStore {
    program: PathBuf,
    /// A `PATH` value to find `secret-tool` on at each call, in place of `program`.
    search: Option<String>,
    account: String,
    timeout: Duration,
}

impl LibsecretStore {
    /// `program` is the absolute path of `secret-tool`; any other path reads as not installed.
    pub fn new(program: PathBuf, account: String) -> Self {
        LibsecretStore {
            program,
            search: None,
            account,
            timeout: TIMEOUT,
        }
    }

    /// `secret-tool` from the folders of `path`, a `PATH` value: one installed later is found.
    #[cfg_attr(windows, expect(dead_code, reason = "Windows uses DPAPI"))]
    fn on_path(path: &str, account: String) -> Self {
        LibsecretStore {
            search: Some(path.to_owned()),
            ..LibsecretStore::new(PathBuf::new(), account)
        }
    }

    fn run(&self, command: &[&str], input: &[u8], timeout: Duration) -> Result<Output, String> {
        let record = ["service", LIBSECRET_SERVICE, "account", &self.account];
        let args: Vec<&str> = command.iter().copied().chain(record).collect();
        let found = self.search.as_deref().map(secret_tool_on);
        let program = found.as_deref().unwrap_or(&self.program);
        run(program, &args, input, timeout)
    }
}

impl OsKeyStore for LibsecretStore {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Libsecret
    }

    fn read(&self) -> MasterRead {
        let out = self
            .run(&["lookup"], b"", self.timeout)
            .map_err(|e| failed("secret-tool", &e))?;
        if out.code == Some(0) && has_text(&out.stdout) {
            return decode_key(&out.stdout);
        }
        if out.code != Some(1) || !out.stderr.is_empty() {
            let exited = format!("secret-tool exited {}", code_text(out.code));
            let none = NO_SERVICE.iter().any(|said| out.stderr.contains(said));
            let miss = if none {
                MasterMiss::Unavailable
            } else {
                MasterMiss::Unreadable
            };
            return Err(miss(if out.stderr.is_empty() {
                exited
            } else {
                format!("{exited}: {}", out.stderr)
            }));
        }
        // `lookup` also exits 1 without a word for an item in a locked collection, so that alone never
        // means "absent". `search --unlock` lists matching items, locked or not: none listed does.
        let found = self
            .run(&["search", "--unlock"], b"", self.timeout)
            .map_err(|e| failed("secret-tool search", &e))?;
        if found.code != Some(0) {
            let why = format!("exited {}: {}", code_text(found.code), found.stderr);
            return Err(failed("secret-tool search", &why));
        }
        if !has_text(&found.stdout) {
            return Err(MasterMiss::Absent);
        }
        match self.run(&["lookup"], b"", self.timeout) {
            Ok(again) if again.code == Some(0) && has_text(&again.stdout) => {
                decode_key(&again.stdout)
            }
            _ => Err(MasterMiss::Unreadable(
                "the Secret Service holds the master key item but it is locked (the keyring unlock was dismissed?)"
                    .to_owned(),
            )),
        }
    }

    fn create(&self, key: &VaultKey) -> bool {
        let mut encoded = js::to_base64(key.expose()).into_bytes();
        // Within the vault's lock.
        let timeout = self.timeout.min(TIMEOUT);
        let done = self.run(&["store", "--label=LUCID engine vault"], &encoded, timeout);
        wipe(&mut encoded);
        done.is_ok_and(|o| o.code == Some(0))
    }
}

// ---- Windows ----

/// Writes a new file and never replaces one: whole or not at all where the file system has hard links.
#[cfg(any(windows, test))]
fn write_new(file: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::fs;
    use std::io::ErrorKind;
    lucid_base::atomic_file::write_atomic_with(file, data, |from, to| {
        match fs::hard_link(from, to) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Err(e),
            Err(_) => {
                let mut new = crate::secret_fallback::create_new_private(to)?;
                let written = new.write_all(data).and_then(|()| new.sync_all());
                drop(new);
                if let Err(e) = written {
                    let _ = fs::remove_file(to);
                    return Err(e);
                }
            }
        }
        // The file has its name; a temporary one that stays is harmless.
        let _ = fs::remove_file(from);
        Ok(())
    })
    .map(|_| ())
}

/// `CryptProtectData` for the current user, its output in `<vault dir>/master.dpapi`.
#[cfg(windows)]
#[derive(Debug)]
struct DpapiStore {
    file: PathBuf,
}

#[cfg(windows)]
impl OsKeyStore for DpapiStore {
    fn kind(&self) -> VaultBackendKind {
        VaultBackendKind::Dpapi
    }

    fn read(&self) -> MasterRead {
        use lucid_base::atomic_file::with_retry;
        let blob = with_retry(|| crate::files::read_bounded(&self.file, MAX_OUTPUT));
        let blob = match blob {
            Ok((blob, _)) => blob,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(MasterMiss::Absent),
            Err(e) => return Err(MasterMiss::Unreadable(format!("master.dpapi: {e}"))),
        };
        let Some(mut key) = dpapi::unprotect(&blob) else {
            return Err(MasterMiss::Unreadable(
                "DPAPI could not decrypt the master key (a different Windows user or machine?)"
                    .to_owned(),
            ));
        };
        let read = <[u8; 32]>::try_from(&key[..]).map(VaultKey::from);
        wipe(&mut key);
        read.map_err(|_| MasterMiss::Unreadable("the master key has the wrong length".to_owned()))
    }

    fn create(&self, key: &VaultKey) -> bool {
        dpapi::protect(key.expose()).is_some_and(|blob| write_new(&self.file, &blob).is_ok())
    }
}

/// DPAPI for the current user, with no prompt.
#[cfg(windows)]
pub mod dpapi {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    use crate::fips_crypto::wipe;

    fn blob(bytes: &mut [u8]) -> Option<CRYPT_INTEGER_BLOB> {
        Some(CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(bytes.len()).ok()?,
            pbData: bytes.as_mut_ptr(),
        })
    }

    /// Copies what Windows allocated, then clears and frees it.
    fn take(out: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
        if out.pbData.is_null() {
            return None;
        }
        let len = usize::try_from(out.cbData).ok()?;
        // SAFETY: on success DPAPI returns an allocation of `cbData` bytes that is now ours alone.
        let bytes = unsafe { std::slice::from_raw_parts_mut(out.pbData, len) };
        let copy = bytes.to_vec();
        wipe(bytes);
        // SAFETY: allocated with LocalAlloc by DPAPI and freed once.
        unsafe { LocalFree(out.pbData.cast()) };
        Some(copy)
    }

    /// Encrypts for the current Windows user; `None` when Windows refuses.
    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        let (mut data, mut entropy) = (data.to_vec(), super::super::VAULT_AAD.as_bytes().to_vec());
        let mut out = CRYPT_INTEGER_BLOB::default();
        let (input, extra) = (blob(&mut data)?, blob(&mut entropy)?);
        // SAFETY: both blobs describe live buffers and `out` receives the result.
        let done = unsafe {
            CryptProtectData(
                &raw const input,
                null(),
                &raw const extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out,
            )
        };
        wipe(&mut data);
        if done == 0 { None } else { take(out) }
    }

    /// Decrypts what [`protect`] made; `None` for another user's or a changed blob.
    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        let (mut data, mut entropy) = (data.to_vec(), super::super::VAULT_AAD.as_bytes().to_vec());
        let mut out = CRYPT_INTEGER_BLOB::default();
        let (input, extra) = (blob(&mut data)?, blob(&mut entropy)?);
        // SAFETY: both blobs describe live buffers and `out` receives the result.
        let done = unsafe {
            CryptUnprotectData(
                &raw const input,
                null_mut(),
                &raw const extra,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut out,
            )
        };
        if done == 0 { None } else { take(out) }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Answers when it is told what.
    struct Slow(Mutex<Receiver<MasterRead>>);

    impl OsKeyStore for Slow {
        fn kind(&self) -> VaultBackendKind {
            VaultBackendKind::Libsecret
        }

        fn read(&self) -> MasterRead {
            let answers = self.0.lock().expect("not poisoned");
            answers.recv().expect("told")
        }

        fn create(&self, _: &VaultKey) -> bool {
            true
        }
    }

    #[test]
    fn a_keyring_that_waits_for_its_user_holds_nobody_up() {
        let (tell, answers) = mpsc::channel();
        let mut store = Background::new(Arc::new(Slow(Mutex::new(answers))));
        store.patience = Duration::from_millis(50);
        store.limit = Duration::from_millis(100);
        let silent = Err(MasterMiss::Unreadable(NOT_ANSWERED.to_owned()));
        let began = Instant::now();
        assert!(store.read() == silent && store.read() == silent);
        assert!(began.elapsed() < Duration::from_secs(5));
        let answer = |mut read: MasterRead| {
            for _ in 0..500 {
                if read != silent {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
                read = store.read();
            }
            read
        };
        tell.send(Ok(VaultKey::from([7; 32]))).expect("sent");
        assert_eq!(answer(store.read()), Ok(VaultKey::from([7; 32])));
        // Asked again, it says at once that there is none.
        let missing = Err(MasterMiss::Unavailable("not installed".to_owned()));
        tell.send(missing.clone()).expect("sent");
        assert_eq!(store.read(), missing);
        // The same after the limit says nothing about whether there is a record.
        assert_eq!(store.read(), silent);
        thread::sleep(store.limit);
        tell.send(missing).expect("sent");
        let given_up = || {
            let asked = store.asked.0.lock().expect("not poisoned");
            asked.answer.clone()
        };
        while given_up().is_none() {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(store.read(), silent);
    }

    /// A tool that never answers must not hold the caller past the time limit, even when a process it
    /// started keeps its output open.
    #[test]
    fn a_tool_that_hangs_is_given_up_on() {
        let start = Instant::now();
        let limit = Duration::from_millis(200);
        let sh = Path::new("/bin/sh");
        let hung = run(sh, &["-c", "sleep 5"], b"", limit);
        assert_eq!(hung.err().as_deref(), Some("timed out"));
        let orphan = run(sh, &["-c", "sleep 2 & exit 0"], b"", limit);
        assert!(orphan.is_err());
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn endless_output_is_refused() {
        let endless = run(
            Path::new("/bin/sh"),
            &["-c", "yes"],
            b"",
            Duration::from_secs(5),
        );
        assert!(endless.is_err());
    }

    #[test]
    fn a_program_without_an_absolute_path_is_not_run() {
        let r = run(Path::new("sh"), &["-c", "exit 0"], b"", TIMEOUT);
        assert_eq!(r.err().as_deref(), Some("not installed"));
    }

    #[test]
    fn a_key_record_that_is_there_is_never_replaced() {
        let dir = std::env::temp_dir().join(format!("lucid-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("master.dpapi");
        write_new(&file, b"first").expect("made");
        let e = write_new(&file, b"second").expect_err("there already");
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&file).expect("kept"), b"first");
        assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_secret_tool_installed_later_is_found() {
        let dir = std::env::temp_dir().join(format!("lucid-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let store = LibsecretStore::on_path(dir.to_str().expect("path"), "account".to_owned());
        assert!(matches!(store.read(), Err(MasterMiss::Unavailable(_))));
        // It knows no item: the lookup says nothing, the search lists nothing.
        let tool = dir.join("secret-tool");
        let script = "#!/bin/sh\n[ \"$1\" = lookup ] && exit 1\nexit 0\n";
        crate::exec_file::executable(&tool, script);
        assert_eq!(store.read(), Err(MasterMiss::Absent));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn dpapi_keeps_the_first_key_record() {
        let dir = std::env::temp_dir().join(format!("lucid-dpapi-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let store = DpapiStore {
            file: dir.join("master.dpapi"),
        };
        assert!(store.create(&VaultKey::from([1; 32])));
        assert!(!store.create(&VaultKey::from([2; 32])));
        assert_eq!(store.read(), Ok(VaultKey::from([1; 32])));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
