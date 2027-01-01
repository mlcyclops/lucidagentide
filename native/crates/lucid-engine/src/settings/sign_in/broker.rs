// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The program of a sign-in at a provider, `omp auth-broker login`, as `startOauthBroker` of `desktop/dev.ts` runs
//! it. It serves the provider's redirect, so it stays alive with both of its pipes read until it ends by itself. The
//! request that started it is answered as soon as the address to open is known.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use lucid_base::owned_child::OwnedChild;
use lucid_vault::auth_vault::BrokerExit;
use lucid_vault::device_code::{DeviceCodeScanner, device_url_allowed, is_show_code_login};
use regex::Regex;
use serde::Deserialize;

use crate::log::log;

/// What the TypeScript engine says of a sign-in or a sign-out: a refusal, or how its program is started. The
/// environment holds keys, so this is never written anywhere.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Plan {
    /// Why no sign-in may start.
    pub refused: Option<String>,
    /// Why the program could not be made ready.
    pub failed: Option<String>,
    /// `String(body.oauthId)`.
    pub oauth_id: String,
    /// The program and its arguments.
    pub argv: Vec<String>,
    /// Its working folder.
    pub cwd: PathBuf,
    /// Its whole environment.
    pub env: HashMap<String, String>,
    /// The answer to the program's first question.
    pub answer: Option<String>,
    /// A login that asks for `yes` first, and may take minutes to show its address.
    pub risk_gated: bool,
    /// The one host the address of such a login is taken from.
    pub url_host: Option<String>,
    /// Whether a sign-in without an address is written to the log.
    pub developer_mode: bool,
}

impl std::fmt::Debug for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plan")
            .field("oauth_id", &self.oauth_id)
            .finish_non_exhaustive()
    }
}

impl Plan {
    /// The program of this plan, with its environment and folder.
    pub(super) fn command(&self) -> Option<Command> {
        let mut command = Command::new(self.argv.first()?);
        command
            .args(&self.argv[1..])
            .current_dir(&self.cwd)
            .env_clear()
            .envs(&self.env);
        Some(command)
    }
}

/// How long the parts of a sign-in are waited for.
#[derive(Debug, Clone, Copy)]
pub(super) struct Waits {
    /// For the address.
    pub url: Duration,
    /// For the code, once the address of a show-the-code login is there.
    pub code: Duration,
}

/// `{ started, url, output, code? }`.
#[expect(clippy::struct_field_names, reason = "the names of the answer")]
#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub(super) struct Started {
    pub started: bool,
    pub url: String,
    pub output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// A program that runs.
pub(super) struct Running {
    stdin: Mutex<Option<ChildStdin>>,
    child: Mutex<OwnedChild>,
    /// This program ended it: how it ended says nothing.
    pub(super) stopped: AtomicBool,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Running").finish_non_exhaustive()
    }
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Running {
    /// Writes `line`, trimmed, to the program. False when it does not take it.
    pub(super) fn write_line(&self, line: &str) -> bool {
        let mut stdin = held(&self.stdin);
        let Some(pipe) = stdin.as_mut() else {
            return false;
        };
        let line = format!("{}\n", lucid_session::util::js_trim(line));
        pipe.write_all(line.as_bytes())
            .and_then(|()| pipe.flush())
            .is_ok()
    }

    /// Closes the program's input, at which `omp auth-broker` ends by itself. One that is being written to keeps it.
    pub(super) fn close_stdin(&self) {
        if let Ok(mut stdin) = self.stdin.try_lock() {
            stdin.take();
        }
    }

    /// Ends the program and all it started.
    pub(super) fn kill(&self) {
        // One that has ended already is what was wanted.
        let _ = held(&self.child).kill_all();
    }

    /// How it ended, once it has.
    pub(super) fn ended(&self) -> Option<BrokerExit> {
        match held(&self.child).try_exit() {
            Ok(Some(Some(0))) => Some(BrokerExit::Clean),
            Ok(Some(_)) | Err(_) => Some(BrokerExit::Failed),
            Ok(None) => None,
        }
    }
}

/// What is kept of one stream: its first part, which the answer shows, and its last, which says why it failed.
#[derive(Default)]
struct Stream {
    text: String,
    head: String,
}

/// How much of each stream is kept.
const KEPT: usize = 256 * 1024;
/// The answer shows this many UTF-16 units.
const SHOWN: usize = 600;

fn head_utf16(text: &str, units: usize) -> &str {
    let mut used = 0;
    let end = text
        .char_indices()
        .find(|(_, c)| {
            used += c.len_utf16();
            used > units
        })
        .map_or(text.len(), |(at, _)| at);
    &text[..end]
}

impl Stream {
    fn push(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        if self.head.len() < SHOWN * 4 {
            self.head = head_utf16(&self.text, SHOWN).to_owned();
        }
        if self.text.len() > KEPT {
            let mut cut = self.text.len() - KEPT;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            self.text.drain(..cut);
        }
    }
}

/// `loginUrlPattern`: a complete address, so one cut by the end of a chunk is not taken.
fn url_pattern(host: Option<&str>) -> Regex {
    let pattern = host.map_or_else(
        || r"(https?://\S+?)\s".to_owned(),
        |host| format!(r"(https://{}/\S*?)\s", regex::escape(host)),
    );
    Regex::new(&pattern).expect("an escaped host")
}

/// Reads one pipe to its end. It goes on when nobody listens, so the program never waits for a reader.
fn drain(mut pipe: impl Read + Send + 'static, of: usize, to: Sender<(usize, Option<String>)>) {
    thread::spawn(move || {
        let mut buffer = [0; 8192];
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    let chunk = String::from_utf8_lossy(&buffer[..n]).into_owned();
                    let _ = to.send((of, Some(chunk)));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let _ = to.send((of, None));
    });
}

/// How long the output of a program that has ended is still waited for: a program it started may keep its pipes open.
const AFTER_END: Duration = Duration::from_millis(500);
/// How often the program is looked at while the request that started it waits, and after that.
const LOOK: Duration = Duration::from_millis(20);
const LOOK_AFTER: Duration = Duration::from_millis(500);

struct Watch {
    plan: Plan,
    waits: Waits,
    running: Arc<Running>,
    answer: Option<Sender<Started>>,
    streams: [Stream; 2],
    codes: Option<DeviceCodeScanner>,
    url_seen: Option<(String, Instant)>,
    risk_answer: Option<String>,
    url: Regex,
}

impl Watch {
    fn finish(&mut self, url: &str) {
        let Some(answer) = self.answer.take() else {
            return;
        };
        let id = &self.plan.oauth_id;
        if url.is_empty() && self.plan.developer_mode {
            log(format_args!("no sign-in address from the program of {id}"));
        }
        // A login that shows a code may only hand out an address of its provider.
        let refused = self.codes.is_some() && !url.is_empty() && !device_url_allowed(id, url);
        if refused {
            log(format_args!(
                "the sign-in program of {id} printed an address outside its list; it is not opened"
            ));
        }
        let [out, err] = &self.streams;
        let shown = if out.head.is_empty() {
            &err.head
        } else {
            &out.head
        };
        // Nobody waits any more when the request was given up.
        let _ = answer.send(Started {
            started: true,
            url: if refused {
                String::new()
            } else {
                url.to_owned()
            },
            output: shown.clone(),
            code: self.codes.as_ref().and_then(DeviceCodeScanner::code),
        });
    }

    fn take(&mut self, of: usize, chunk: &str) {
        self.streams[of].push(chunk);
        if let Some(codes) = self.codes.as_mut() {
            codes.push(chunk, false);
        }
        let [out, err] = &self.streams;
        let both = format!("{}\n{}", out.text, err.text);
        // Written at the start it would be read before the question is there, and the login would wait for ever.
        if self.risk_answer.is_some()
            && both.contains(r#"Type "yes""#)
            && let Some(yes) = self.risk_answer.take()
        {
            self.running.write_line(&yes);
        }
        if self.answer.is_none() {
            return;
        }
        // Each stream on its own: joined, the end of one would pass for the end of an address cut by a chunk.
        let found = self.url.captures(&out.text);
        let found = found.or_else(|| self.url.captures(&err.text));
        let Some(url) = found.map(|c| c[1].to_owned()) else {
            return;
        };
        match &self.codes {
            Some(codes) if codes.code().is_none() => {
                if self.url_seen.is_none() {
                    self.url_seen = Some((url, Instant::now() + self.waits.code));
                }
            }
            _ => self.finish(&url),
        }
    }

    fn run(
        mut self,
        output: &Receiver<(usize, Option<String>)>,
        on_end: impl FnOnce(BrokerExit, &str, &str),
    ) {
        let until = Instant::now() + self.waits.url;
        let mut open = 2;
        let mut ended: Option<(BrokerExit, Instant)> = None;
        let mut on_end = Some(on_end);
        loop {
            if ended.is_none() {
                ended = self.running.ended().map(|exit| (exit, Instant::now()));
            }
            let look = if self.answer.is_some() {
                LOOK
            } else {
                LOOK_AFTER
            };
            match output.recv_timeout(look) {
                Ok((of, Some(chunk))) => self.take(of, &chunk),
                Ok((_, None)) => {
                    open -= 1;
                    if open == 0 {
                        self.finish("");
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => thread::sleep(look),
            }
            if let Some((url, at)) = &self.url_seen
                && Instant::now() >= *at
            {
                let url = url.clone();
                self.finish(&url);
            }
            if Instant::now() >= until {
                self.finish("");
            }
            if let Some((exit, at)) = ended
                && (open == 0 || at.elapsed() >= AFTER_END)
                && let Some(on_end) = on_end.take()
            {
                let [out, err] = &self.streams;
                on_end(exit, &out.text, &err.text);
            }
            if on_end.is_none() && open == 0 {
                break;
            }
        }
    }
}

/// Starts the program of `plan`. `begun` is given the running program before anything is read from it, and `on_end`
/// what it wrote once it has ended. The receiver gets the answer to the request.
///
/// # Errors
/// The program could not be started.
pub(super) fn start(
    plan: Plan,
    waits: Waits,
    begun: impl FnOnce(&Arc<Running>),
    on_end: impl FnOnce(&Arc<Running>, BrokerExit, &str, &str) + Send + 'static,
) -> io::Result<Receiver<Started>> {
    let mut command = plan
        .command()
        .ok_or_else(|| io::Error::other("no program was named"))?;
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = OwnedChild::spawn(&mut command)?;
    let (chunks, output) = mpsc::channel();
    if let Some(pipe) = child.take_stdout() {
        drain(pipe, 0, chunks.clone());
    }
    if let Some(pipe) = child.take_stderr() {
        drain(pipe, 1, chunks);
    }
    let running = Arc::new(Running {
        stdin: Mutex::new(child.take_stdin()),
        child: Mutex::new(child),
        stopped: AtomicBool::new(false),
    });
    begun(&running);
    // A risk-gated login gets its answer once it asks; any other question is answered at once.
    let risk_answer = plan.answer.clone().filter(|_| plan.risk_gated);
    if let Some(answer) = plan.answer.as_deref().filter(|_| !plan.risk_gated) {
        running.write_line(answer);
    }
    let (answer, answered) = mpsc::channel();
    let watch = Watch {
        url: url_pattern(plan.url_host.as_deref()),
        codes: is_show_code_login(&plan.oauth_id).then(DeviceCodeScanner::default),
        plan,
        waits,
        running: Arc::clone(&running),
        answer: Some(answer),
        streams: Default::default(),
        url_seen: None,
        risk_answer,
    };
    thread::spawn(move || {
        watch.run(&output, |exit, out, err| on_end(&running, exit, out, err));
    });
    Ok(answered)
}

#[cfg(all(test, unix))]
mod tests;
