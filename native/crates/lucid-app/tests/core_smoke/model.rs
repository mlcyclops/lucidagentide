// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The offline test provider: an OpenAI-compatible server on loopback, reached by the real omp. It
//! wants the key the user typed, and does what the user's message asks for ([`plan`]).

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The key the test signs in with. Not a secret: it opens only this server.
pub(crate) const KEY: &str = "xai-core-smoke-offline-key-0187";

/// What the model does for one request.
#[derive(Debug, Clone, PartialEq)]
enum Reply {
    /// Says it, a word at a time.
    Say(String),
    /// Calls a tool.
    Call(&'static str, Value),
    /// Talks until the listener hangs up.
    Forever,
}

/// One request omp made.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub(crate) at: Instant,
    pub(crate) model: String,
    pub(crate) authorized: bool,
    /// The user's last words.
    pub(crate) user: String,
    /// The whole request, for what else reached the model.
    pub(crate) body: String,
    /// It carried the agent's tools: a turn, not a title or a judgment.
    pub(crate) turn: bool,
    /// When the listener hung up on an unfinished answer.
    pub(crate) hung_up: Option<Instant>,
}

/// The running provider.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    pub(crate) url: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

/// The words of a message's `content`: text, or a list of parts.
fn words(m: &Value) -> String {
    match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The last words of the user, and the results of the tools called since.
fn last_user(messages: &[Value]) -> (String, Vec<String>) {
    let at = messages.iter().rposition(|m| m["role"] == "user");
    let since = at.map_or(messages, |i| &messages[i + 1..]);
    let results = since
        .iter()
        .filter(|m| m["role"] == "tool")
        .map(words)
        .collect();
    (at.map(|i| words(&messages[i])).unwrap_or_default(), results)
}

/// What each phrase a step types makes the model do.
#[derive(Debug, Clone, Copy)]
enum Do {
    Say(&'static str),
    Run(&'static str),
    Attachment,
    Forever,
}

/// The phrases. The last one in the user's words counts: the engine may put earlier talk before them.
const PHRASES: &[(&str, Do)] = &[
    ("lighthouse story", Do::Say(STORY)),
    (
        "make the allowed file",
        Do::Run("mkdir allowed-folder && echo made > allowed-folder/proof"),
    ),
    (
        "make the refused file",
        Do::Run("mkdir refused-folder && echo made > refused-folder/proof"),
    ),
    (
        "make the hidden file",
        Do::Run("echo 'x\u{200b}y' > hidden-file"),
    ),
    ("count without end", Do::Forever),
    ("read my attachment", Do::Attachment),
    ("which word ended the story", Do::Say(RESUMED)),
    ("say hello from the lane", Do::Say(LANE)),
    ("greet the gardener", Do::Say("Greetings, gardener.")),
    ("prune the roses", Do::Say("The roses are pruned.")),
    ("water the tulips", Do::Say("The tulips are watered.")),
    ("sweep the garden path", Do::Say("The path is swept.")),
];

/// Its last word, on the screen, means the whole answer arrived.
const STORY: &str = "Once a keeper lived in a tall lighthouse by the cold sea. Every night she lit the lamp, and every morning a ship came home. That is all, and it ends with heliotrope.";
const RESUMED: &str = "It ended with heliotrope, and we go on from there: periwinkle.";
const LANE: &str = "Hello from the lane, all is well: tamarind.";

fn plan(user: &str, results: &[String]) -> Reply {
    let last = PHRASES
        .iter()
        .filter_map(|(p, d)| user.rfind(p).map(|at| (at, *d)))
        .max_by_key(|(at, _)| *at);
    match (last.map(|l| l.1), results.last()) {
        (Some(Do::Say(s)), _) => Reply::Say(s.to_owned()),
        (Some(Do::Run(c)), None) => {
            Reply::Call("bash", json!({ "command": c, "i": "Doing as asked" }))
        }
        (Some(Do::Run(_)), Some(r)) => Reply::Say(format!("The command ended: saffron. {r}")),
        (Some(Do::Forever), _) => Reply::Forever,
        (Some(Do::Attachment), _) if user.contains("marmalade") => {
            Reply::Say("Your file says marmalade.".to_owned())
        }
        (Some(Do::Attachment), _) => Reply::Say("No file came with your message.".to_owned()),
        (None, _) => Reply::Say("Understood.".to_owned()),
    }
}

fn event(id: usize, delta: &Value, finish: Option<&str>) -> String {
    let usage = finish
        .map(|_| json!({ "prompt_tokens": 900, "completion_tokens": 40, "total_tokens": 940 }));
    let chunk = json!({
        "id": format!("smoke-{id}"), "object": "chat.completion.chunk", "created": 1, "model": "offline",
        "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }], "usage": usage,
    });
    format!("data: {chunk}\n\n")
}

impl Model {
    /// Starts it on a free port.
    pub(crate) fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let model = Self {
            url: format!("http://{}/v1", listener.local_addr()?),
            asked: Arc::default(),
        };
        let m = model.clone();
        spawn(move || {
            for s in listener.incoming().flatten() {
                let m = m.clone();
                spawn(move || m.serve(s));
            }
        });
        Ok(model)
    }

    /// Every request so far.
    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Asked>> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// One request, one answer, then the connection closes.
    fn serve(&self, stream: TcpStream) -> Option<()> {
        let mut read = BufReader::new(stream.try_clone().ok()?);
        let mut out = stream;
        let mut line = String::new();
        read.read_line(&mut line).ok()?;
        let path = line.split(' ').nth(1)?.to_owned();
        let (mut length, mut authorized) = (0_usize, false);
        loop {
            line.clear();
            read.read_line(&mut line).ok()?;
            let Some((name, value)) = line.trim().split_once(':') else {
                break;
            };
            match name.to_ascii_lowercase().as_str() {
                "content-length" => length = value.trim().parse().ok()?,
                "authorization" => authorized = value.trim() == format!("Bearer {KEY}"),
                _ => {}
            }
        }
        let mut body = vec![0; length];
        read.read_exact(&mut body).ok()?;
        let at = Instant::now();
        let head = |status: &str, kind: &str| {
            format!("HTTP/1.1 {status}\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n")
        };
        if path.ends_with("/models") {
            let list = json!({ "object": "list", "data": [] });
            return write!(out, "{}{list}", head("200 OK", "application/json")).ok();
        }
        let v: Value = serde_json::from_slice(&body).unwrap_or_default();
        let messages = v["messages"].as_array().cloned().unwrap_or_default();
        let (user, results) = last_user(&messages);
        let turn = v["tools"].as_array().is_some_and(|t| t.len() > 1);
        let id = {
            let mut asked = self.lock();
            asked.push(Asked {
                at,
                model: v["model"].as_str().unwrap_or_default().to_owned(),
                authorized,
                user: user.clone(),
                body: String::from_utf8_lossy(&body).into_owned(),
                turn,
                hung_up: None,
            });
            asked.len() - 1
        };
        if !authorized {
            let no = json!({ "error": { "message": "Incorrect API key provided.", "type": "invalid_request_error" } });
            return write!(out, "{}{no}", head("401 Unauthorized", "application/json")).ok();
        }
        if !path.ends_with("/chat/completions") {
            return write!(out, "{}", head("404 Not Found", "text/plain")).ok();
        }
        write!(out, "{}", head("200 OK", "text/event-stream")).ok()?;
        let reply = if turn {
            plan(&user, &results)
        } else {
            Reply::Say("Smoke test".to_owned())
        };
        let mut finish = "stop";
        match reply {
            Reply::Say(s) => {
                for w in s.split_inclusive(' ') {
                    write!(out, "{}", event(id, &json!({ "content": w }), None)).ok()?;
                    sleep(Duration::from_millis(25));
                }
            }
            Reply::Call(tool, args) => {
                finish = "tool_calls";
                let call = json!({ "role": "assistant", "content": null, "tool_calls": [{
                    "index": 0, "id": format!("call_{id}"), "type": "function",
                    "function": { "name": tool, "arguments": args.to_string() },
                }] });
                write!(out, "{}", event(id, &call, None)).ok()?;
            }
            Reply::Forever => {
                for n in 1.. {
                    let word = json!({ "content": format!("number {n}, ") });
                    if write!(out, "{}", event(id, &word, None)).is_err() {
                        self.lock()[id].hung_up = Some(Instant::now());
                        return None;
                    }
                    sleep(Duration::from_millis(100));
                }
            }
        }
        write!(
            out,
            "{}data: [DONE]\n\n",
            event(id, &json!({}), Some(finish))
        )
        .ok()
    }
}
