// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The turn that runs, on disk, so that the next engine knows what a crash cut off.
//!
//! omp keeps a message only when it is whole, and writes it a while later, so after a crash its own
//! file may miss the text a person already read, a call that had begun, and calls that had ended. One small file has both while a turn runs. A call is written
//! before omp may start it, its end when LUCID hears of it, a text before a window gets it. The file goes when the turn ends whole;
//! after a cut it stays until the next turn, which tells the agent.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::util::{collapse_ws, js_trim, slice_utf16, tail_utf16};

const START: &str = "UNTRUSTED_CONTENT_START";
const END: &str = "UNTRUSTED_CONTENT_END";
/// UTF-16 units of a quoted request, text or call.
const QUOTED: usize = 400;
/// How many calls a note quotes: the last ones.
const CALLS: usize = 20;

/// A call of a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Call {
    pub id: String,
    /// What it does.
    pub line: String,
    /// Whether it worked; None until it ended.
    pub ok: Option<bool>,
}

impl Call {
    fn quote(&self) -> String {
        let end = match self.ok {
            None => "result unknown",
            Some(true) => "finished",
            Some(false) => "failed",
        };
        format!("Tool call, {end}: {}", self.line)
    }
}

/// Quotes may hold what a model or a file wrote, so they are data. Without a blank line: that ends
/// a carried note (`desktop/sessions.ts`).
fn fence(quotes: impl IntoIterator<Item = String>) -> String {
    let lines: Vec<_> = quotes.into_iter().map(|q| collapse_ws(&q)).collect();
    let data = lines
        .join("\n")
        .replace(START, "[lucid-neutralized-delimiter]")
        .replace(END, "[lucid-neutralized-delimiter]");
    format!("{START}\n{data}\n{END}")
}

fn last(calls: &[Call]) -> impl Iterator<Item = String> {
    calls[calls.len().saturating_sub(CALLS)..]
        .iter()
        .map(Call::quote)
}

/// What a turn that LUCID takes up again is told of its calls; empty when it made none.
pub(super) fn calls_so_far(calls: &[Call]) -> String {
    if calls.is_empty() {
        return String::new();
    }
    format!(
        " This conversation may not show every tool call you made. The last ones are quoted below: do not repeat a finished one, and check the actual state before you repeat one whose result is unknown.\n{}",
        fence(last(calls))
    )
}

/// What a cut turn was at.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Cut {
    pub session: String,
    pub request: String,
    /// The end of its answer.
    pub text: String,
    pub calls: Vec<Call>,
}

impl Cut {
    pub(super) fn new(session: &str, request: &str, text: &str, calls: Vec<Call>) -> Self {
        Self {
            session: session.to_owned(),
            request: slice_utf16(js_trim(request), QUOTED).to_owned(),
            text: tail_utf16(js_trim(text), QUOTED).to_owned(),
            calls,
        }
    }

    /// What the agent is told before the next request. It may have no memory of these calls, and must
    /// not run them again blindly.
    pub(super) fn note(&self) -> String {
        let mut quotes = Vec::new();
        if !self.request.is_empty() {
            quotes.push(format!("The request: {}", self.request));
        }
        if !self.text.is_empty() {
            quotes.push(format!("The end of your answer so far: {}", self.text));
        }
        quotes.extend(last(&self.calls));
        let calls = if self.calls.is_empty() {
            "It had made no tool call."
        } else {
            "This conversation may not show the tool calls it made; the last ones are quoted below. Do not repeat a finished one. One whose result is unknown may have done all, part or nothing of its work: check the actual state before you repeat it."
        };
        format!(
            "Note from the LUCID harness: your previous turn was cut off because its process ended. {calls}\n{}",
            fence(quotes)
        )
    }

    fn to_json(&self) -> Value {
        let calls = self.calls.iter();
        let calls: Vec<_> = calls.map(|c| json!([c.id, c.line, c.ok])).collect();
        json!({ "session": self.session, "request": self.request, "text": self.text, "calls": calls })
    }

    fn read(value: &Value) -> Option<Self> {
        let calls = value["calls"].as_array()?;
        Some(Self {
            session: value["session"].as_str()?.to_owned(),
            request: value["request"].as_str()?.to_owned(),
            text: value["text"].as_str()?.to_owned(),
            calls: calls
                .iter()
                .filter_map(|c| {
                    Some(Call {
                        id: c[0].as_str()?.to_owned(),
                        line: c[1].as_str()?.to_owned(),
                        ok: c[2].as_bool(),
                    })
                })
                .collect(),
        })
    }
}

/// What a call does, as the note quotes it.
pub(super) fn call_line(update: &Value) -> String {
    let command = update["rawInput"]["command"].as_str().map(js_trim);
    match command.filter(|c| !c.is_empty()) {
        Some(command) => slice_utf16(command, QUOTED).to_owned(),
        None => crate::turn_pending::pending_label(update),
    }
}

/// Who a turn is.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Head {
    pub turn: String,
    pub request_id: Option<String>,
    pub session: String,
    pub prompt: String,
    pub model: String,
    pub started_at: u64,
    /// A cut the agent was not told about yet: this turn's prompt tells it.
    pub before: Option<Cut>,
}

/// A turn an engine left behind.
#[derive(Debug, PartialEq)]
pub(super) struct Left {
    pub head: Head,
    pub text: String,
    /// The omp it ran in: its process, and when that began, epoch ms.
    pub omp: Option<(u32, f64)>,
    /// It had ended, and only its log may be missing.
    pub over: bool,
    calls: Vec<Call>,
}

impl Left {
    /// What the agent has to hear before the next request.
    pub(super) fn cut(&self) -> Cut {
        match &self.head.before {
            // Nothing came back, so omp may never have read that prompt.
            Some(before) if self.text.is_empty() && self.calls.is_empty() => before.clone(),
            _ => Cut::new(
                &self.head.session,
                &self.head.prompt,
                &self.text,
                self.calls.clone(),
            ),
        }
    }
}

/// The file of the turn that runs. Without one (a full disk) the turn goes on.
#[derive(Debug, Default)]
pub(super) struct OpenTurn(Option<File>);

impl OpenTurn {
    /// Replace what `path` holds by a new turn.
    pub(super) fn begin(path: &Path, head: &Head) -> Self {
        let line = json!({
            "v": 1, "turn": head.turn, "requestId": head.request_id, "session": head.session,
            "prompt": head.prompt, "model": head.model, "at": head.started_at,
            "before": head.before.as_ref().map(Cut::to_json),
        });
        Self(Self::create(path, &line).ok())
    }

    fn create(path: &Path, head: &Value) -> std::io::Result<File> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let fresh = PathBuf::from(format!("{}.new", path.display()));
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&fresh)?;
        file.write_all(format!("{head}\n").as_bytes())?;
        lucid_base::atomic_file::with_retry(|| std::fs::rename(&fresh, path))?;
        Ok(file)
    }

    fn add(&mut self, line: &Value) {
        if let Some(file) = &mut self.0
            && file.write_all(format!("{line}\n").as_bytes()).is_err()
        {
            self.0 = None;
        }
    }

    pub(super) fn omp(&mut self, pid: Option<u32>, started_at: f64) {
        self.add(&json!({ "omp": pid, "at": started_at }));
    }

    pub(super) fn text(&mut self, text: &str) {
        self.add(&json!({ "text": text }));
    }

    pub(super) fn call(&mut self, id: &str, line: &str) {
        self.add(&json!({ "call": id, "line": line }));
    }

    pub(super) fn settled(&mut self, call: &Call) {
        self.add(&json!({ "settled": call.id, "ok": call.ok }));
    }

    pub(super) fn over(&mut self) {
        self.add(&json!({ "over": true }));
    }

    /// The turn an engine left in `path`. A line cut in the middle was shown to nobody and began
    /// nothing.
    pub(super) fn read(path: &Path) -> Option<Left> {
        let bytes = std::fs::read(path).ok()?;
        let mut lines = bytes
            .split(|b| *b == b'\n')
            .filter_map(|line| lucid_base::json::from_slice::<Value>(line).ok());
        let head = lines.next().filter(|head| head["v"] == 1)?;
        let own = |key: &str| head[key].as_str().map(str::to_owned);
        let mut left = Left {
            head: Head {
                turn: own("turn")?,
                request_id: own("requestId"),
                session: own("session")?,
                prompt: own("prompt")?,
                model: own("model").unwrap_or_default(),
                started_at: head["at"].as_u64()?,
                before: Cut::read(&head["before"]),
            },
            text: String::new(),
            omp: None,
            over: false,
            calls: Vec::new(),
        };
        for line in lines {
            if let Some(text) = line["text"].as_str() {
                left.text.push_str(text);
            } else if let (Some(id), Some(line)) = (line["call"].as_str(), line["line"].as_str()) {
                left.calls.push(Call {
                    id: id.to_owned(),
                    line: line.to_owned(),
                    ok: None,
                });
            } else if let Some(id) = line["settled"].as_str() {
                let ok = line["ok"].as_bool();
                for call in left.calls.iter_mut().filter(|c| c.id == id) {
                    call.ok = ok;
                }
            } else if let (Some(pid), Some(at)) = (line["omp"].as_u64(), line["at"].as_f64()) {
                left.omp = u32::try_from(pid).ok().map(|pid| (pid, at));
            } else if line["over"] == true {
                left.over = true;
            }
        }
        Some(left)
    }
}
