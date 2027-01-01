//! The Bun Response / `AbortSignal` / Bun.serve cases of `chat_stream.test.ts` are not portable (see PORTING.md).
//! Ported here: the callback-failure path, the heartbeat rule, event framing, close semantics.
#![expect(
    clippy::assert_is_empty,
    reason = "assertions kept verbatim from the TS tests"
)]
use lucid_session::chat_stream::*;
use serde_json::{Value, json};

fn lines(buf: &[u8]) -> Vec<Value> {
    String::from_utf8(buf.to_vec())
        .expect("stream output is UTF-8")
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_str(l).expect("each line is JSON"))
        .collect()
}

#[test]
fn ts_chat_stream_callback_failure_emits_an_explicit_error_and_done() {
    let mut s = NdjsonStream::new(Vec::new(), 0);
    s.emit(&json!({"type":"token","text":"partial"}), 1);
    s.fail("throw", &"private backend failure details", 2);
    assert!(!s.is_open());
    let raw = s.into_inner();
    let ev = lines(&raw);
    let types: Vec<&str> = ev.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["token", "error", "done"]);
    assert!(!ev[1]["message"].as_str().unwrap().is_empty());
    assert!(
        !String::from_utf8(raw)
            .unwrap()
            .contains("private backend failure details")
    );
}

#[test]
fn ts_chat_stream_normal_completion_closes_and_later_emits_are_dropped() {
    let mut s = NdjsonStream::new(Vec::new(), 0);
    s.emit(&json!({"type":"done"}), 1);
    s.close();
    s.emit(&json!({"type":"token","text":"late"}), 2);
    s.close();
    assert_eq!(lines(&s.into_inner()), vec![json!({"type":"done"})]);
}

#[test]
fn ts_chat_stream_a_quiet_live_connection_sends_a_heartbeat() {
    let mut s = NdjsonStream::new(Vec::new(), 1_000);
    s.tick(1_000 + HEARTBEAT_IDLE_MS - 1);
    s.tick(1_000 + HEARTBEAT_IDLE_MS);
    // a ping counts as a send: the next ping needs another full idle period
    s.tick(1_000 + HEARTBEAT_IDLE_MS + HEARTBEAT_CHECK_MS);
    assert_eq!(lines(&s.into_inner()), vec![json!({"type":"ping"})]);
}

#[test]
fn heartbeat_resets_on_every_send() {
    let mut s = NdjsonStream::new(Vec::new(), 0);
    s.emit(&json!({"type":"token"}), 14_000);
    s.tick(15_000);
    s.tick(28_999);
    s.tick(29_000);
    let ev = lines(&s.into_inner());
    assert_eq!(ev.len(), 2);
    assert_eq!(ev[1], json!({"type":"ping"}));
}

#[test]
fn constants_match_the_ts() {
    assert_eq!(HEARTBEAT_IDLE_MS, 15_000);
    assert_eq!(HEARTBEAT_CHECK_MS, 1_000);
}

#[test]
fn encode_event_is_compact_json_plus_newline() {
    assert_eq!(
        encode_event(&json!({"type":"x","n":1})),
        b"{\"type\":\"x\",\"n\":1}\n"
    );
    assert_eq!(
        encode_event(&json!("é\u{1F600}")),
        "\"é\u{1F600}\"\n".as_bytes()
    );
}

struct Broken;
impl std::io::Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("gone"))
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_write_error_closes_the_stream_instead_of_panicking() {
    let mut s = NdjsonStream::new(Broken, 0);
    s.emit(&json!({"type":"token"}), 1);
    assert!(!s.is_open());
    s.emit(&json!({"type":"token"}), 2);
}

#[test]
fn fail_reports_once_and_never_reopens() {
    let mut s = NdjsonStream::new(Vec::new(), 0);
    s.fail("a", &"x", 1);
    s.fail("a", &"y", 2);
    let ev = lines(&s.into_inner());
    assert_eq!(ev.len(), 2);
}
