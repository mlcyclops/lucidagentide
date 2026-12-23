// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Unicode scanner as a program (ADR-R008): server.py's contract (ADR-0002), one JSON line in,
//! one JSON line out. It reports findings or an error and never decides that a text is safe.
//!
//! `lucid-scanner --version` prints the scanner and Unicode versions.

mod json;
mod scan;
// Written by scanner-sidecar/gen_rust.py, and compared with it byte for byte.
#[rustfmt::skip]
mod tables;

use std::fmt::Write as _;
use std::io::{self, BufRead, Write};
use std::panic::catch_unwind;
use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some_and(|a| a == "--version") {
        let line = format!(
            "lucid-scanner {} scanner {} unicode {}",
            env!("CARGO_PKG_VERSION"),
            tables::SCANNER_VERSION,
            tables::UNICODE_VERSION
        );
        return match writeln!(io::stdout(), "{line}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    match serve(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // The caller may be gone, and there is no one else to tell.
            let _ = writeln!(io::stderr(), "lucid-scanner: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Answer every line of `input` until it ends.
fn serve(input: &mut impl BufRead, output: &mut impl Write) -> io::Result<()> {
    let mut raw = Vec::new();
    let mut reply = String::new();
    loop {
        raw.clear();
        if input.read_until(b'\n', &mut raw)? == 0 {
            return Ok(());
        }
        // server.py reads in Python's text mode, which ends a line at "\r" too on Windows only.
        for line in raw.split(|&b| b == b'\n' || (cfg!(windows) && b == b'\r')) {
            if line.is_empty() {
                continue;
            }
            // server.py ends on bytes it cannot decode, and so does this.
            let line = std::str::from_utf8(line)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "request is not UTF-8"))?;
            reply.clear();
            handle(line, &mut reply);
            reply.push('\n');
            output.write_all(reply.as_bytes())?;
            output.flush()?;
        }
    }
}

/// Write the reply to one request line.
fn handle(line: &str, reply: &mut String) {
    let request = match json::parse(line) {
        Ok(request) => request,
        Err(why) => return refuse(reply, None, &["invalid-json: ", why]),
    };
    let json::Request::Object { id, text } = request else {
        return refuse(reply, None, &["request-not-object"]);
    };
    let Some(id) = id else {
        return refuse(reply, None, &["missing-or-invalid-id"]);
    };
    let Some(text) = text else {
        return refuse(reply, Some(&id), &["missing-or-invalid-text"]);
    };
    // A fault in the scan answers this request with an error, which blocks it.
    let Ok(findings) = catch_unwind(|| scan::inspect(&text)) else {
        return refuse(reply, Some(&id), &["scan-failed: panic"]);
    };
    reply.push_str("{\"id\": ");
    json::write_string(reply, id);
    reply.push_str(", \"findings\": [");
    for (n, f) in findings.iter().enumerate() {
        if n > 0 {
            reply.push_str(", ");
        }
        write!(
            reply,
            "{{\"type\": \"{}\", \"codepoint\": \"U+{:04X}\", \"index\": {}, \"severity\": \"{}\", \"name\": ",
            f.kind.name(),
            f.code,
            f.index,
            f.kind.severity()
        )
        .expect("writing to a String");
        json::write_string(reply, scan::char_name(f.code).bytes().map(u32::from));
        reply.push('}');
    }
    reply.push_str("], \"scanner_version\": \"");
    reply.push_str(tables::SCANNER_VERSION);
    reply.push_str("\"}");
}

/// An error reply. `why` is fixed text: nothing of the scanned text is ever in it.
fn refuse(reply: &mut String, id: Option<&[u32]>, why: &[&str]) {
    reply.push_str("{\"id\": ");
    match id {
        Some(id) => json::write_string(reply, id.iter().copied()),
        None => reply.push_str("null"),
    }
    reply.push_str(", \"error\": ");
    json::write_string(reply, why.iter().flat_map(|s| s.bytes()).map(u32::from));
    reply.push('}');
}
