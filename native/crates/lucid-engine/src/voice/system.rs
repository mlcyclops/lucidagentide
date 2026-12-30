// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The machine the group `voice` runs on: its specs, downloads, the whisper-server process and its port.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs as _};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use lucid_base::exe_path::{is_executable, program_path, system_tool, system32_exe};
use lucid_media::whisper_capability::{Accel, MachineSpecs};
use lucid_media::whisper_manager::{HttpResponse, left_whisper_servers, spawn_whisper_server};
use lucid_media::whisper_runtime::WhisperProc;

use super::System;

/// How long a health check may take (`AbortSignal.timeout(2000)`).
const HEALTH_WAIT: Duration = Duration::from_secs(2);
/// How long a server on this computer may take to accept a connection.
const ACCEPT_WAIT: Duration = Duration::from_millis(200);

/// Node's `process.platform`.
pub(super) fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        other => other,
    }
}

/// Node's `process.arch`.
pub(super) fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    }
}

/// This machine.
#[derive(Debug)]
pub struct Machine {
    env: HashMap<String, String>,
    platform: String,
    downloads: Downloads,
}

/// The `curl` processes whose answers are being read, so that they can be ended.
#[derive(Debug, Default)]
struct Downloads(Mutex<Vec<Weak<Mutex<Child>>>>);

impl Downloads {
    fn add(&self, curl: &Arc<Mutex<Child>>) {
        let mut running = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        running.retain(|c| c.strong_count() > 0);
        running.push(Arc::downgrade(curl));
    }

    /// Kills them: the read of each body ends in an error.
    fn end(&self) {
        let running = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        for curl in running.iter().filter_map(Weak::upgrade) {
            // It may have ended by itself.
            let _ = curl.lock().unwrap_or_else(PoisonError::into_inner).kill();
        }
    }
}

impl Machine {
    /// The machine with the environment programs are looked up in.
    pub fn new(env: HashMap<String, String>, platform: String) -> Self {
        Self {
            env,
            platform,
            downloads: Downloads::default(),
        }
    }

    fn tool(&self, name: &str) -> Result<String, String> {
        system_tool(name, &self.env, &self.platform, is_executable).map_err(|e| e.to_string())
    }
}

impl System for Machine {
    fn specs(&self) -> MachineSpecs {
        MachineSpecs {
            arch: arch().to_owned(),
            platform: self.platform.clone(),
            total_ram_gb: total_memory().map_or(f64::NAN, |bytes| {
                #[expect(
                    clippy::as_conversions,
                    clippy::cast_precision_loss,
                    reason = "GB of memory, as JavaScript divides a Number"
                )]
                let bytes = bytes as f64;
                bytes / 1e9
            }),
            cpu_cores: std::thread::available_parallelism()
                .map_or(1, |n| u32::try_from(n.get()).unwrap_or(u32::MAX)),
            accel: Some(if self.platform == "darwin" {
                Accel::Metal
            } else {
                Accel::Cpu
            }),
        }
    }

    fn fetch(&self, url: &str) -> Result<HttpResponse, String> {
        curl(&self.tool("curl")?, url, &self.downloads)
    }

    fn cancel_downloads(&self) {
        self.downloads.end();
    }

    fn spawn(&self, bin: &str, args: &[String]) -> WhisperProc {
        spawn_whisper_server(bin, args)
    }

    fn health(&self, port: u16) -> bool {
        health(port).unwrap_or(false)
    }

    fn accepts(&self, host: &str, port: u16) -> bool {
        let host = host.trim_start_matches('[').trim_end_matches(']');
        (host, port).to_socket_addrs().is_ok_and(|mut addresses| {
            addresses.any(|a| TcpStream::connect_timeout(&a, ACCEPT_WAIT).is_ok())
        })
    }

    fn reap_port(&self, port: u16) {
        // Best effort: the caller asks the port again.
        let _ = self.reap(port);
    }

    fn reap_left_servers(&self) {
        for pid in left_whisper_servers() {
            terminate(pid);
        }
    }

    fn kill_server(&self, pid: u32) {
        force(pid);
    }

    fn which(&self, name: &str) -> Option<String> {
        program_path(name, &self.env, &self.platform, is_executable)
    }

    fn sleep(&self, ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }
}

impl Machine {
    /// Ends whatever listens on `port`. whisper.cpp binds `SO_REUSEPORT`, so a second server would share the port.
    fn reap(&self, port: u16) -> Result<(), String> {
        if self.platform == "win32" {
            let out = output(
                Command::new(system32_exe("NETSTAT.EXE", &self.env)).args(["-ano", "-p", "TCP"]),
            )?;
            for pid in windows_listeners(&out, port) {
                let _ = Command::new(system32_exe("taskkill.exe", &self.env))
                    .args(["/PID", &pid.to_string(), "/F"])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            return Ok(());
        }
        // Many Linux systems have no lsof.
        let pids = match self.which("lsof") {
            None if self.platform == "linux" => left_whisper_servers(),
            lsof => {
                let lsof = lsof.ok_or("lsof is not installed")?;
                let out = output(Command::new(lsof).args([
                    "-ti",
                    &format!("tcp:{port}"),
                    "-sTCP:LISTEN",
                ]))?;
                out.lines().filter_map(|l| l.trim().parse().ok()).collect()
            }
        };
        for pid in pids {
            if pid > 0 && pid != std::process::id() {
                terminate(pid);
            }
        }
        Ok(())
    }
}

/// The process ids `netstat -ano -p TCP` names as listening on `port`.
fn windows_listeners(netstat: &str, port: u16) -> Vec<u32> {
    netstat
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (proto, local, _remote, state, pid) =
                (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
            let listens =
                proto.eq_ignore_ascii_case("TCP") && state.eq_ignore_ascii_case("LISTENING");
            let on = local.rsplit_once(':')?.1.parse::<u16>().ok()? == port;
            (listens && on).then(|| pid.parse().ok()).flatten()
        })
        .collect()
}

#[cfg(unix)]
fn terminate(pid: u32) {
    signal(pid, rustix::process::Signal::TERM);
}

#[cfg(windows)]
fn terminate(_pid: u32) {}

#[cfg(unix)]
fn force(pid: u32) {
    signal(pid, rustix::process::Signal::KILL);
}

/// What asks a server to end on Windows already ends it.
#[cfg(windows)]
fn force(_pid: u32) {}

#[cfg(unix)]
fn signal(pid: u32, signal: rustix::process::Signal) {
    use rustix::process::{Pid, kill_process};
    if let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        // It may be gone already.
        let _ = kill_process(pid, signal);
    }
}

fn output(command: &mut Command) -> Result<String, String> {
    let out = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `GET /health` on the server, answered with `{"status": "ok"}`.
fn health(port: u16) -> io::Result<bool> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&addr, HEALTH_WAIT)?;
    stream.set_read_timeout(Some(HEALTH_WAIT))?;
    stream.set_write_timeout(Some(HEALTH_WAIT))?;
    write!(
        stream,
        "GET /health HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )?;
    let mut reply = Vec::new();
    stream.take(64 * 1024).read_to_end(&mut reply)?;
    let reply = String::from_utf8_lossy(&reply);
    let Some((head, body)) = reply.split_once("\r\n\r\n") else {
        return Ok(false);
    };
    let ok = head
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .is_some_and(|s| (200..300).contains(&s));
    Ok(ok && serde_json::from_str::<serde_json::Value>(body).is_ok_and(|v| v["status"] == "ok"))
}

/// Total memory in bytes.
#[cfg(target_os = "linux")]
fn total_memory() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = info.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    kb.trim()
        .trim_end_matches("kB")
        .trim()
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}

/// Total memory in bytes.
#[cfg(target_os = "macos")]
fn total_memory() -> Option<u64> {
    let out = Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Total memory in bytes.
#[cfg(windows)]
fn total_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: u32::try_from(size_of::<MEMORYSTATUSEX>()).ok()?,
        dwMemoryLoad: 0,
        ullTotalPhys: 0,
        ullAvailPhys: 0,
        ullTotalPageFile: 0,
        ullAvailPageFile: 0,
        ullTotalVirtual: 0,
        ullAvailVirtual: 0,
        ullAvailExtendedVirtual: 0,
    };
    // SAFETY: `status` is a valid MEMORYSTATUSEX with its length set, as the call requires.
    let ok = unsafe { GlobalMemoryStatusEx(&raw mut status) };
    (ok != 0).then_some(status.ullTotalPhys)
}

/// Total memory in bytes.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn total_memory() -> Option<u64> {
    None
}

/// TS `writeStream`: the body into `path`, reporting the bytes as they land.
pub(super) fn write_stream(
    path: &str,
    mut body: Box<dyn Read>,
    on_bytes: &mut dyn FnMut(u64),
) -> Result<u64, String> {
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut buf = vec![0; 64 * 1024];
    let mut total = 0;
    loop {
        let n = body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        let n = u64::try_from(n).unwrap_or(u64::MAX);
        total += n;
        on_bytes(n);
    }
    file.flush().map_err(|e| e.to_string())?;
    Ok(total)
}

/// TS `readHead`: the first `n` bytes of a file.
pub(super) fn read_head(path: &str, n: usize) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut head = Vec::with_capacity(n);
    file.take(u64::try_from(n).unwrap_or(u64::MAX))
        .read_to_end(&mut head)
        .map_err(|e| e.to_string())?;
    Ok(head)
}

/// One GET with the system `curl`, HTTPS only, redirects followed. The answer's head is read here, the body as it
/// comes.
///
/// ponytail: the system `curl` stands in for an HTTP client with TLS, which no crate of the workspace has yet; it also
/// takes the proxy of the environment. A client crate replaces it once the engine needs more than these downloads.
fn curl(curl: &str, url: &str, downloads: &Downloads) -> Result<HttpResponse, String> {
    let mut child = Command::new(curl)
        .args([
            // First, or curl reads the user's `~/.curlrc`, which can add text to the body.
            "-q",
            "-sS",
            "-L",
            "--max-redirs",
            "10",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            // A download holds the locks and the turn of Install and Start, so one that stands still has to end.
            "--connect-timeout",
            "30",
            "--speed-limit",
            "1",
            "--speed-time",
            "60",
            "--suppress-connect-headers",
            "-D",
            "-",
            "--",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut out = BufReader::new(child.stdout.take().ok_or("curl has no output")?);
    let errors = child.stderr.take();
    let child = Arc::new(Mutex::new(child));
    downloads.add(&child);
    // Dropped on every way out, which ends and reaps it.
    let mut running = Running {
        child,
        errors,
        done: false,
    };
    loop {
        let Some(head) = head(&mut out).map_err(|e| e.to_string())? else {
            return Err(running
                .finish()
                .err()
                .unwrap_or_else(|| "no answer".to_owned()));
        };
        if head.followed() {
            continue;
        }
        return Ok(HttpResponse {
            ok: (200..300).contains(&head.status),
            status: head.status,
            content_length: head.length,
            body: Some(Box::new(Body { out, running })),
        });
    }
}

/// The head of one answer.
#[derive(Debug, PartialEq, Eq)]
struct Head {
    status: u16,
    /// `content-length`.
    length: Option<String>,
    /// Whether it has a `location`.
    moved: bool,
}

impl Head {
    /// An interim answer, or a redirect that curl follows: the next head is the one.
    fn followed(&self) -> bool {
        (100..200).contains(&self.status) || (300..400).contains(&self.status) && self.moved
    }
}

/// One head; `None` at the end of the output.
fn head(out: &mut impl BufRead) -> io::Result<Option<Head>> {
    let mut line = String::new();
    if out.read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    let mut head = Head {
        status,
        length: None,
        moved: false,
    };
    loop {
        line.clear();
        if out.read_line(&mut line)? == 0 || line.trim().is_empty() {
            return Ok(Some(head));
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            if name.eq_ignore_ascii_case("content-length") {
                head.length = Some(value.trim().to_owned());
            } else if name.eq_ignore_ascii_case("location") {
                head.moved = true;
            }
        }
    }
}

/// One `curl` process until it has been waited for.
struct Running {
    child: Arc<Mutex<Child>>,
    errors: Option<ChildStderr>,
    done: bool,
}

impl Running {
    /// Waits for curl; its message when it failed.
    fn finish(&mut self) -> Result<(), String> {
        let mut stderr = String::new();
        // Read without the lock, so that it can still be killed meanwhile.
        if let Some(mut e) = self.errors.take() {
            let _ = e.read_to_string(&mut stderr);
        }
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let status = child.wait().map_err(|e| e.to_string())?;
        self.done = true;
        if status.success() {
            return Ok(());
        }
        let message = stderr.trim();
        Err(if message.is_empty() {
            format!("curl ended with {status}")
        } else {
            message.chars().take(300).collect()
        })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.done {
            let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The body of an answer; its end is an error when curl failed on the way.
struct Body {
    out: BufReader<ChildStdout>,
    running: Running,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.out.read(buf)?;
        if n == 0 && !self.running.done {
            self.running.finish().map_err(io::Error::other)?;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::Downloads;
    use super::{Head, head, windows_listeners};

    /// `curl()` with the stand-in `curl`.
    #[cfg(unix)]
    fn stand_in_curl(
        curl: &std::path::Path,
        downloads: &Downloads,
    ) -> lucid_media::whisper_manager::HttpResponse {
        let curl = curl.to_str().expect("UTF-8");
        super::curl(curl, "https://example.invalid/m.bin", downloads).expect("an answer")
    }

    /// A download whose server stalls after some bytes ends when the downloads are ended, and reads as failed.
    #[cfg(unix)]
    #[test]
    fn ending_the_downloads_ends_a_body_that_stands_still() {
        use std::io::Read as _;
        let dir = std::env::temp_dir().join(format!("voice-curl-ended-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        let curl = dir.join("curl");
        // `exec`: the process that is killed is the one that holds the output.
        crate::exec_file::executable(
            &curl,
            "#!/bin/sh\nprintf 'HTTP/1.1 200 OK\\r\\nContent-Length: 5\\r\\n\\r\\nhe'\nexec sleep 60\n",
        );
        let downloads = Downloads::default();
        let res = stand_in_curl(&curl, &downloads);
        let mut body = res.body.expect("a body");
        let mut first = [0; 2];
        body.read_exact(&mut first).expect("the first bytes");
        let began = std::time::Instant::now();
        downloads.end();
        let rest = body.read_to_end(&mut Vec::new());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(rest.is_err(), "{rest:?}");
        assert!(began.elapsed().as_secs() < 30);
    }

    #[test]
    fn a_redirect_with_a_length_is_followed_to_the_answer() {
        let out = "HTTP/2 302 \r\ncontent-length: 0\r\nlocation: https://cdn.example/m.bin\r\n\r\n\
                   HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";
        let mut out = std::io::Cursor::new(out.as_bytes());
        let first = head(&mut out).expect("read").expect("a head");
        assert!(first.followed(), "{first:?}");
        let second = head(&mut out).expect("read").expect("a head");
        assert_eq!(
            second,
            Head {
                status: 200,
                length: Some("5".to_owned()),
                moved: false
            }
        );
        assert!(!second.followed());
        let mut body = String::new();
        std::io::Read::read_to_string(&mut out, &mut body).expect("read");
        assert_eq!(body, "hello");
    }

    /// A curl that, as the real one does, writes what a `~/.curlrc` asks for after the body, unless `-q` comes first.
    #[cfg(unix)]
    #[test]
    fn the_users_curlrc_does_not_reach_the_body() {
        let dir = std::env::temp_dir().join(format!("voice-curl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        let curl = dir.join("curl");
        crate::exec_file::executable(
            &curl,
            "#!/bin/sh\nprintf 'HTTP/1.1 200 OK\\r\\nContent-Length: 5\\r\\n\\r\\nhello'\n[ \"$1\" = -q ] || printf '200'\n",
        );
        let res = stand_in_curl(&curl, &Downloads::default());
        let mut body = String::new();
        std::io::Read::read_to_string(&mut res.body.expect("a body"), &mut body).expect("read");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((res.status, body.as_str()), (200, "hello"));
    }

    /// curl itself ends a transfer that stands still, when it is told to.
    #[cfg(unix)]
    #[test]
    fn curl_is_told_to_end_a_download_that_stands_still() {
        let dir = std::env::temp_dir().join(format!("voice-curl-slow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("made");
        let curl = dir.join("curl");
        crate::exec_file::executable(
            &curl,
            "#!/bin/sh\nprintf 'HTTP/1.1 200 OK\\r\\nContent-Length: 1000\\r\\n\\r\\n'\necho \"$@\"\n",
        );
        let res = stand_in_curl(&curl, &Downloads::default());
        let mut given = String::new();
        std::io::Read::read_to_string(&mut res.body.expect("a body"), &mut given).expect("read");
        let _ = std::fs::remove_dir_all(&dir);
        for limit in ["--connect-timeout 30", "--speed-limit 1 --speed-time 60"] {
            assert!(given.contains(limit), "{given}");
        }
    }

    #[test]
    fn a_redirect_without_a_place_is_the_answer() {
        let mut out = std::io::Cursor::new(&b"HTTP/1.1 304 Not Modified\r\n\r\n"[..]);
        assert!(!head(&mut out).expect("read").expect("a head").followed());
    }

    #[test]
    fn netstat_listeners_on_the_port_only() {
        let out = "  Proto  Local Address          Foreign Address        State           PID\r\n  \
                   TCP    127.0.0.1:9111         0.0.0.0:0              LISTENING       4242\r\n  \
                   TCP    127.0.0.1:91110        0.0.0.0:0              LISTENING       7\r\n  \
                   TCP    127.0.0.1:9111         127.0.0.1:5000         ESTABLISHED     9\r\n  \
                   TCP    [::]:9111              [::]:0                 LISTENING       11\r\n";
        assert_eq!(windows_listeners(out, 9111), [4242, 11]);
    }
}
