// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of the framing, heartbeat rule and failure path of desktop/chat_stream.ts.
use serde_json::{Value, json};
use std::io::Write;

pub const HEARTBEAT_IDLE_MS: u64 = 15_000;
pub const HEARTBEAT_CHECK_MS: u64 = 1_000;

pub fn encode_event(event: &Value) -> Vec<u8> {
    let mut v = serde_json::to_vec(event).unwrap_or_default();
    v.push(b'\n');
    v
}

pub struct NdjsonStream<W: Write> {
    writer: W,
    open: bool,
    last_send: u64,
    reported_failure: bool,
}

impl<W: Write> NdjsonStream<W> {
    pub fn new(writer: W, now_ms: u64) -> Self {
        Self {
            writer,
            open: true,
            last_send: now_ms,
            reported_failure: false,
        }
    }
    pub fn emit(&mut self, event: &Value, now_ms: u64) {
        if !self.open {
            return;
        }
        match self
            .writer
            .write_all(&encode_event(event))
            .and_then(|_| self.writer.flush())
        {
            Ok(()) => self.last_send = now_ms,
            Err(_) => self.close(),
        }
    }
    pub fn tick(&mut self, now_ms: u64) {
        if now_ms.saturating_sub(self.last_send) >= HEARTBEAT_IDLE_MS {
            self.emit(&json!({"type": "ping"}), now_ms);
        }
    }
    pub fn fail(&mut self, label: &str, error: &dyn std::fmt::Display, now_ms: u64) {
        if !self.reported_failure {
            self.reported_failure = true;
            eprintln!("[chat-stream] {label} callback failed: {error}");
        }
        self.emit(
            &json!({"type": "error", "message": "The chat stream failed."}),
            now_ms,
        );
        self.emit(&json!({"type": "done"}), now_ms);
        self.close();
    }
    pub fn close(&mut self) {
        self.open = false;
    }
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn into_inner(self) -> W {
        self.writer
    }
}
