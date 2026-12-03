// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! lucid-nc: the `nc HOST PORT` subset the Antigravity CLI's tool bridge needs (issue #722).
//!
//! agy reaches omp's loopback MCP bridge by running `nc <host> <port>` and speaking newline-delimited JSON over
//! the child's stdio. Windows ships no netcat, so LUCID stages this as `bin/netcat/nc.exe` and appends that folder
//! to the agent's PATH (desktop/runtime.ts); a netcat the user already has wins. It connects, copies stdin to the
//! socket and the socket to stdout, half-closes the socket when stdin ends, and exits when the peer closes. Flags
//! (`-q 0`, `-N`, `-w 5`, ...) are accepted and ignored: only the host and port matter for this use. It never
//! listens.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

/// Flags that take a value in common netcats; their value is not a positional argument.
const VALUE_FLAGS: &[&str] = &["-w", "-q", "-i", "-s", "-p", "-x", "-X", "-I", "-O", "-T", "-V"];

/// The host and port from netcat-style arguments, skipping flags and their values.
fn target(args: &[String]) -> Option<(String, u16)> {
    let mut positional = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a.starts_with('-') && a.len() > 1 {
            if VALUE_FLAGS.contains(&a.as_str()) {
                i += 1;
            }
        } else {
            positional.push(a.clone());
        }
        i += 1;
    }
    if positional.len() != 2 {
        return None;
    }
    let port = positional[1].parse::<u16>().ok().filter(|p| *p > 0)?;
    Some((positional[0].clone(), port))
}

fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no address");
    for addr in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn pump(mut from: impl Read, mut to: impl Write) -> io::Result<()> {
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = from.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        to.write_all(&buf[..n])?;
        to.flush()?;
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("lucid-nc {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let Some((host, port)) = target(&args) else {
        eprintln!("usage: nc [flags] HOST PORT");
        return ExitCode::from(2);
    };
    let stream = match connect(&host, port) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("nc: {host}:{port}: {e}");
            return ExitCode::from(1);
        }
    };
    let _ = stream.set_nodelay(true);
    let upstream = match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("nc: {e}");
            return ExitCode::from(1);
        }
    };
    thread::spawn(move || {
        let _ = pump(io::stdin().lock(), &upstream);
        let _ = upstream.shutdown(Shutdown::Write);
    });
    match pump(&stream, io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        // The bridge closes its end when agy's turn ends; a reset or broken pipe then is the normal finish.
        Err(e) if matches!(e.kind(), io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nc: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::target;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn host_and_port() {
        assert_eq!(target(&args(&["127.0.0.1", "4242"])), Some(("127.0.0.1".into(), 4242)));
    }

    #[test]
    fn flags_and_their_values_are_skipped() {
        assert_eq!(target(&args(&["-N", "-q", "0", "-w", "5", "localhost", "80"])), Some(("localhost".into(), 80)));
    }

    #[test]
    fn bad_input_is_refused() {
        assert_eq!(target(&args(&["localhost"])), None);
        assert_eq!(target(&args(&["localhost", "0"])), None);
        assert_eq!(target(&args(&["localhost", "http"])), None);
        assert_eq!(target(&args(&["a", "1", "b"])), None);
    }
}
