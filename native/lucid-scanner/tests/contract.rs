// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The program against `golden.tsv`, the replies of the Python scanner (scanner-sidecar/gen_rust.py
//! writes it). The wide comparison with a live Python is scanner-sidecar/tests/test_rust_parity.py.

use std::io::Write;
use std::process::{Command, Output, Stdio};

/// Run the program on `input` and wait for it to end.
fn run(input: Vec<u8>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-scanner"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the scanner starts");
    let mut stdin = child.stdin.take().expect("stdin is piped");
    // Written from a thread: the replies would fill their pipe before all requests are in.
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child
        .wait_with_output()
        .expect("the scanner ends at end of input");
    let _ = writer.join().expect("the writer does not panic");
    out
}

fn replies(input: &str) -> Vec<String> {
    let out = run(input.as_bytes().to_vec());
    assert!(out.status.success(), "exit {:?}", out.status);
    String::from_utf8(out.stdout)
        .expect("replies are ASCII")
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn answers_what_python_answers() {
    // A checkout with CRLF line ends must not change the table.
    let golden = include_str!("golden.tsv");
    let rows: Vec<(&str, &str)> = golden
        .lines()
        .map(|l| l.split_once('\t').expect("request<TAB>reply"))
        .collect();
    let input: String = rows.iter().map(|(q, _)| format!("{q}\n")).collect();
    let got = replies(&input);
    assert_eq!(got.len(), rows.len(), "one reply per request");
    for ((request, want), got) in rows.iter().zip(&got) {
        // The words after "invalid-json: " are the parser's own.
        let cut = |s: &str| match s.split_once("\"invalid-json: ") {
            Some((head, _)) => format!("{head}\"invalid-json"),
            None => s.to_owned(),
        };
        assert_eq!(cut(got), cut(want), "request: {request}");
    }
}

#[test]
fn an_index_counts_code_points() {
    // Two characters outside the BMP before the finding: index 2, not 4 (UTF-16) or 8 (UTF-8 bytes).
    let got = replies("{\"id\":\"a\",\"text\":\"\u{1f389}\u{1d400}\u{200b}\"}\n");
    assert!(
        got[0].contains(r#""codepoint": "U+200B", "index": 2,"#),
        "{got:?}"
    );
}

#[test]
fn splits_lines_as_python_does() {
    let got = replies(
        "{\"id\":\"a\",\"text\":\"\"}\r\n\n{\"id\":\"b\",\"text\":\"\"}\r{\"id\":\"c\",\"text\":\"\"}\n{\"id\":\"d\",\"text\":\"\u{2028}\"}",
    );
    // A lone "\r" ends a line on Windows only, as in Python's text mode. Elsewhere "b" and "c" are one
    // line, which is not JSON.
    let want: &[&str] = if cfg!(windows) {
        &[
            r#"{"id": "a""#,
            r#"{"id": "b""#,
            r#"{"id": "c""#,
            r#"{"id": "d""#,
        ]
    } else {
        &[r#"{"id": "a""#, r#"{"id": null"#, r#"{"id": "d""#]
    };
    assert_eq!(got.len(), want.len(), "{got:?}");
    for (reply, start) in got.iter().zip(want) {
        assert!(reply.starts_with(start), "{got:?}");
    }
}

#[test]
fn a_byte_order_mark_is_invalid_json() {
    let got = replies("\u{feff}{\"id\":\"a\",\"text\":\"\"}\n");
    assert!(
        got[0].starts_with(r#"{"id": null, "error": "invalid-json: "#),
        "{got:?}"
    );
}

#[test]
fn nesting_past_the_limit_is_an_error_and_not_a_crash() {
    let deep = |n: usize| {
        format!(
            "{{\"id\":\"a\",\"text\":\"\",\"policy\":{}{}}}\n",
            "[".repeat(n),
            "]".repeat(n)
        )
    };
    // The golden table holds the exact limit; a million deep must not overflow a stack either.
    assert!(replies(&deep(60))[0].starts_with(r#"{"id": "a", "findings": []"#));
    let got = replies(&deep(1_000_000));
    assert!(
        got[0].starts_with(r#"{"id": null, "error": "invalid-json: "#),
        "{got:?}"
    );
}

#[test]
fn bytes_that_are_not_utf8_end_the_program() {
    // server.py cannot decode them either, so no reply may claim a scan.
    let out = run(b"{\"id\":\"a\",\"text\":\"\xff\"}\n".to_vec());
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
}

#[test]
fn names_its_versions() {
    let out = Command::new(env!("CARGO_BIN_EXE_lucid-scanner"))
        .arg("--version")
        .output()
        .expect("the scanner starts");
    // Both versions are the Python scanner's own.
    let of = |source: &'static str, name: &str| {
        source
            .lines()
            .find_map(|l| {
                l.strip_prefix(name)?
                    .strip_prefix(" = \"")?
                    .strip_suffix('"')
            })
            .expect("the version is set")
    };
    let scanner = include_str!("../../../scanner-sidecar/scanner.py");
    let data = include_str!("../../../scanner-sidecar/unicode_data.py");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!(
            "lucid-scanner 0.1.0 scanner {} unicode {}",
            of(scanner, "SCANNER_VERSION"),
            of(data, "UNICODE_VERSION")
        )
    );
}
