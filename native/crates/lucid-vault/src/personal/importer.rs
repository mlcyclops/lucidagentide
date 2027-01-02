// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Chat export import: `harness/personal/importer.ts`, and of `desktop/personal.ts` the reading of the export a user
//! picked and the estimate before an import.
//!
//! An import goes in two halves, so that no lock is held while the scanner or a model is asked: [`gather`] asks about
//! every user message and keeps the candidates of the clean ones, [`ImportRun::remember`] adds them to the graph read
//! afterwards. Only the user's own words teach, and a message that is not clean and trusted teaches nothing. Confining
//! the picked path to the home folder is the caller's job.
//!
//! A message the scanner refuses is blocked, and the run goes on. A scanner that gives no answer is not a refusal:
//! [`gather`] waits for its first answer before the first message, asks a second time about a message that got none,
//! and then stops as failed ([`ImportRun::failure`]). A message an earlier run of the same vendor learned from is
//! left alone ([`imported`]), so the same file can be imported again without doubles.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use lucid_base::scanner_sidecar::{Scanner, Wait};
use sha2::{Digest as _, Sha256};

use super::adapters::{self, Conversation, ParsedExport, Role, Vendor};
use super::distiller::{self, Candidate, Distilled, Extractor, Turn};
use super::export::locale_compare;
use super::json::{self, Object, Text, Value};
use super::ops::{Isolation, Scope};
use super::{Graph, unzip};

/// At most this many user messages get a model call per import.
pub const MODEL_IMPORT_CAP: usize = 500;
/// How long an import waits for a scanner that has not answered: a slow computer can need this to start one.
pub const SCANNER_WAIT: Duration = Duration::from_mins(1);
/// [`ImportRun::failure`] of a scanner that gave no first answer.
const NOT_STARTED: &str = "The security scanner did not answer, so the import did not start. Nothing was imported. Try \
                           the import again in a minute.";
/// The files of `ChatGPT` and Claude, of Gemini Takeout and of Grok.
const EXPORT_FILES: [&str; 3] = [
    "conversations.json",
    "MyActivity.json",
    "prod-grok-backend.json",
];

/// How an import is run.
#[derive(Clone, Copy)]
#[expect(clippy::exhaustive_structs, reason = "the options of one call")]
pub struct Options<'a> {
    /// Whose export.
    pub vendor: Vendor,
    /// The compartment the facts go to.
    pub scope: Scope,
    /// Heuristic, or a model. A model is usually capped with [`MODEL_IMPORT_CAP`].
    pub extractor: &'a Extractor<'a>,
    /// The most user messages to process.
    pub max_messages: Option<usize>,
    /// Set to stop.
    pub cancel: Option<&'a AtomicBool>,
    /// Set by an extractor that can ask no more: the run ends before the message it was asked about, not as cancelled.
    pub halt: Option<&'a AtomicBool>,
    /// How long the scanner has when it has not answered: [`SCANNER_WAIT`].
    pub scanner_wait: Duration,
    /// What earlier runs learned from: [`imported`].
    pub done: &'a HashSet<String>,
}

impl std::fmt::Debug for Options<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("vendor", &self.vendor)
            .field("scope", &self.scope)
            .field("max_messages", &self.max_messages)
            .finish_non_exhaustive()
    }
}

/// Where an import is (`ImportProgressTick`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the fields of the TypeScript interface"
)]
pub struct Tick {
    /// Conversations finished.
    pub conversations: usize,
    /// Conversations in the export.
    pub total_conversations: usize,
    /// User messages processed.
    pub messages: usize,
    /// User messages that will be processed.
    pub total_messages: usize,
    /// Facts to remember so far.
    pub learned: usize,
    /// Messages refused so far.
    pub blocked: usize,
}

/// What an import did (`ImportSummary`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the fields of the TypeScript interface"
)]
pub struct Summary {
    /// Whose export.
    pub vendor: Vendor,
    /// Conversations in the export.
    pub conversations: usize,
    /// User messages processed.
    pub messages: usize,
    /// Facts remembered.
    pub learned: usize,
    /// User messages refused.
    pub blocked: usize,
    /// User messages left out by the cap.
    pub skipped: usize,
    /// Whether a model extracted.
    pub model: bool,
    /// Whether the run was stopped.
    pub cancelled: bool,
}

impl Summary {
    /// `"heuristic"` or `"model"`.
    pub const fn extractor(&self) -> &'static str {
        if self.model { "model" } else { "heuristic" }
    }
}

/// The candidates of one clean message.
struct Pending<'a> {
    text: &'a Text,
    /// Which message this was, noted on its facts.
    source: String,
    run_id: String,
    found: Vec<Candidate>,
}

/// An import whose messages were all asked about, not yet in a graph.
pub struct ImportRun<'a> {
    scope: Scope,
    session_id: String,
    pending: Vec<Pending<'a>>,
    summary: Summary,
    /// Conversations that were walked.
    walked: usize,
    failed: Option<String>,
}

impl std::fmt::Debug for ImportRun<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportRun")
            .field("summary", &self.summary)
            .finish_non_exhaustive()
    }
}

impl ImportRun<'_> {
    /// What the run did so far; `learned` counts what [`ImportRun::remember`] will add.
    pub fn summary(&self) -> Summary {
        self.summary
    }

    /// Why the run stopped before its end, in words for the user. What was learned before is kept.
    pub fn failure(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    /// Whether there is nothing to write.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// Adds what was learned, message by message as TypeScript does, and gives the summary. Facts of a stopped run
    /// are kept.
    ///
    /// # Errors
    /// [`Isolation`] when `graph` is not the store of the scope.
    pub fn remember(&self, graph: &mut Graph) -> Result<Summary, Isolation> {
        let mut learned = 0;
        for message in &self.pending {
            let turn = Turn {
                user_text: message.text,
                scope: self.scope,
                session_id: Some(&self.session_id),
                run_id: Some(&message.run_id),
            };
            let before = graph.facts.len();
            learned += distiller::remember(graph, &message.found, &turn)?;
            for fact in &mut graph.facts[before..] {
                fact.0
                    .set("provenance_artifact_id", message.source.as_str());
            }
        }
        Ok(Summary {
            learned,
            ..self.summary
        })
    }

    /// The fields of the `personal_facts_imported` audit line.
    pub fn audit_fields(&self, summary: &Summary) -> Object {
        #[expect(
            clippy::as_conversions,
            clippy::cast_precision_loss,
            reason = "a count of messages in memory is far below 2^53"
        )]
        let count = |n: usize| Value::Number(n as f64);
        Object::new()
            .with("vendor", summary.vendor.as_str())
            .with("scope", self.scope.as_str())
            .with("extractor", summary.extractor())
            .with("conversations", count(self.walked))
            .with("messages", count(summary.messages))
            .with("learned", count(summary.learned))
            .with("blocked", count(summary.blocked))
            .with("skipped", count(summary.skipped))
    }
}

fn teaches(message: &adapters::Message) -> bool {
    message.role == Role::User && !adapters::trim(&message.text).is_empty()
}

/// The session of a vendor's imported facts.
fn session_of(vendor: Vendor) -> String {
    format!("import:{}", vendor.as_str())
}

/// Which message this is, noted on its facts.
fn source_of(text: &Text) -> String {
    format!(
        "msg:{:x}",
        Sha256::digest(text.to_string_lossy().as_bytes())
    )
}

/// The messages earlier imports of `vendor` into `scope` learned from, as the facts of `graph` say.
pub fn imported(graph: &Graph, vendor: Vendor, scope: Scope) -> HashSet<String> {
    let (session, scope) = (Text::from(session_of(vendor)), Text::from(scope.as_str()));
    graph
        .facts
        .iter()
        .filter(|f| f.source_session_id() == Some(&session) && f.scope() == &scope)
        .filter_map(|f| f.provenance_artifact_id())
        .map(|id| id.to_string_lossy().into_owned())
        .collect()
}

/// Whether the scanner answers within `wait`. It is asked about no text, so the first message of an import is not
/// refused for a scanner that is still starting.
fn scanner_answers(scanner: &Scanner, wait: Duration, cancel: Option<&AtomicBool>) -> bool {
    let until = Instant::now().checked_add(wait);
    loop {
        let left = until.map_or(wait, |until| {
            until.saturating_duration_since(Instant::now())
        });
        if left.is_zero() || cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return false;
        }
        let asked = Wait {
            timeout: left,
            cancel,
        };
        match scanner.scan_waiting("", Some(&asked)) {
            Ok(_) => return true,
            // It is there; each message is judged on its own.
            Err(e) if e.answered() => return true,
            Err(_) => std::thread::sleep(left.min(Duration::from_millis(250))),
        }
    }
}

/// [`ImportRun::failure`] of a scanner that stopped answering on the way.
fn stopped_after(messages: usize) -> String {
    format!(
        "The security scanner stopped answering, so the import stopped after {messages} messages. What was learned up \
         to there is saved. Import the same file again for the rest."
    )
}

/// The messages that teach, conversation by conversation, each with what it is noted as: only the user's own words,
/// and only those no earlier run learned from.
fn still_to_learn<'a>(
    conversations: &'a [Conversation],
    done: &HashSet<String>,
) -> Vec<Vec<(&'a Text, String)>> {
    conversations
        .iter()
        .map(|c| {
            c.messages
                .iter()
                .filter(|m| teaches(m))
                .map(|m| (&m.text, source_of(&m.text)))
                .filter(|(_, source)| !done.contains(source))
                .collect()
        })
        .collect()
}

/// The candidates of one message. No answer of the scanner is no verdict: it is asked once more, with the time a
/// starting scanner needs.
fn ask_about(
    scanner: &Scanner,
    text: &Text,
    options: &Options<'_>,
) -> Result<Vec<Candidate>, Distilled> {
    let ask = |wait| distiller::candidates(scanner, text, options.extractor, options.cancel, wait);
    let first = ask(None);
    if matches!(&first, Err(refused) if refused.no_answer) {
        return ask(Some(options.scanner_wait));
    }
    first
}

/// `importConversations` up to the write: asks the scanner, and for a clean message the extractor, about every user
/// message. Blocks the calling thread. The caller checks the scope against its graph before
/// ([`super::ops::check_scope`]).
pub fn gather<'a>(
    scanner: &Scanner,
    conversations: &'a [Conversation],
    options: &Options<'_>,
    mut progress: impl FnMut(Tick),
) -> ImportRun<'a> {
    let stopped = || options.cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let halted = || options.halt.is_some_and(|h| h.load(Ordering::Relaxed));
    let cap = options.max_messages.unwrap_or(usize::MAX);
    let todo = still_to_learn(conversations, options.done);
    let total_messages = todo.iter().map(Vec::len).sum::<usize>().min(cap);
    let mut run = ImportRun {
        scope: options.scope,
        session_id: session_of(options.vendor),
        pending: Vec::new(),
        summary: Summary {
            vendor: options.vendor,
            conversations: conversations.len(),
            messages: 0,
            learned: 0,
            blocked: 0,
            skipped: 0,
            model: matches!(options.extractor, Extractor::Model(_)),
            cancelled: false,
        },
        walked: 0,
        failed: None,
    };
    let mut tick = |walked: usize, s: &Summary| {
        progress(Tick {
            conversations: walked,
            total_conversations: conversations.len(),
            messages: s.messages,
            total_messages,
            learned: s.learned,
            blocked: s.blocked,
        });
    };
    tick(0, &run.summary);
    if total_messages > 0 && !scanner_answers(scanner, options.scanner_wait, options.cancel) {
        if stopped() {
            run.summary.cancelled = true;
        } else {
            run.failed = Some(NOT_STARTED.to_owned());
        }
        return run;
    }
    // The messages this run learned from: the same words again teach nothing new.
    let mut learned_from = HashSet::new();
    'all: for conversation in &todo {
        if stopped() {
            run.summary.cancelled = true;
            break;
        }
        let run_id = format!("{}:{}", run.session_id, run.walked);
        for (text, source) in conversation {
            // Asked about every message: one conversation can be hundreds of slow model calls.
            if stopped() {
                run.summary.cancelled = true;
                break;
            }
            if run.summary.messages >= cap {
                run.summary.skipped += 1;
                continue;
            }
            run.summary.messages += 1;
            if learned_from.contains(source) {
                tick(run.walked, &run.summary);
                continue;
            }
            let found = ask_about(scanner, text, options);
            if halted() {
                run.summary.messages -= 1;
                break 'all;
            }
            match found {
                Ok(found) => {
                    run.summary.learned += found.len();
                    if !found.is_empty() {
                        learned_from.insert(source);
                        run.pending.push(Pending {
                            text,
                            source: source.clone(),
                            run_id: run_id.clone(),
                            found,
                        });
                    }
                }
                Err(refused) if refused.no_answer => {
                    run.summary.messages -= 1;
                    if stopped() {
                        run.summary.cancelled = true;
                    } else {
                        run.failed = Some(stopped_after(run.summary.messages));
                    }
                    break;
                }
                Err(refused) => run.summary.blocked += usize::from(refused.blocked),
            }
            tick(run.walked, &run.summary);
        }
        run.walked += 1;
        tick(run.walked, &run.summary);
        if run.summary.cancelled || run.failed.is_some() {
            break;
        }
    }
    run
}

/// The size of an export (`ImportEstimate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "the fields of the TypeScript interface"
)]
pub struct Estimate {
    /// Whose export.
    pub vendor: Vendor,
    /// Conversations.
    pub conversations: usize,
    /// User messages that would teach.
    pub user_messages: usize,
    /// Their length in UTF-16 units.
    pub user_chars: usize,
}

/// Counts what an import of `parsed` would process. No scan, no store.
pub fn estimate(parsed: &ParsedExport) -> Estimate {
    let mut out = Estimate {
        vendor: parsed.vendor,
        conversations: parsed.conversations.len(),
        user_messages: 0,
        user_chars: 0,
    };
    for message in parsed.conversations.iter().flat_map(|c| &c.messages) {
        if teaches(message) {
            out.user_messages += 1;
            out.user_chars += message.text.len_utf16();
        }
    }
    out
}

fn parse(bytes: &[u8]) -> Result<Value, String> {
    // A byte that is not UTF-8 becomes U+FFFD, as when Node reads a file as text.
    json::parse(String::from_utf8_lossy(bytes).as_bytes())
        .ok_or_else(|| "That export file isn't valid JSON.".into())
}

fn bad_zip(e: impl std::fmt::Display) -> String {
    format!("Couldn't read that .zip: {e}")
}

fn from_zip(buf: &[u8]) -> Result<Value, String> {
    let mut shards =
        unzip::read_zip_entries_matching(buf, adapters::is_conversation_shard).map_err(bad_zip)?;
    shards.sort_by(|a, b| locale_compare(&a.name, &b.name));
    let merged =
        adapters::merge_conversation_shards(shards.into_iter().filter_map(|s| parse(&s.data).ok()));
    if !merged.is_empty() {
        return Ok(Value::Array(merged));
    }
    for name in EXPORT_FILES {
        if let Some(entry) = unzip::read_zip_entry(buf, name).map_err(bad_zip)? {
            return parse(&entry);
        }
    }
    Err("That .zip has no conversations(-NNN).json / MyActivity.json / prod-grok-backend.json inside.".into())
}

fn is_zip(name: &str) -> bool {
    name.to_lowercase().ends_with(".zip")
}

fn from_folder(folder: &Path) -> Result<Value, String> {
    let entries = fs::read_dir(folder).and_then(|dir| {
        dir.map(|entry| entry.map(|e| (e.file_name().to_string_lossy().into_owned(), e.path())))
            .collect::<io::Result<Vec<(String, PathBuf)>>>()
    });
    let Ok(mut entries) = entries else {
        return Err("Couldn't read that folder.".into());
    };
    entries.sort();
    // Loose shards: the sharded ChatGPT export.
    let shards = entries
        .iter()
        .filter(|(name, _)| adapters::is_conversation_shard(name))
        .filter_map(|(_, path)| parse(&fs::read(path).ok()?).ok());
    let merged = adapters::merge_conversation_shards(shards);
    if !merged.is_empty() {
        return Ok(Value::Array(merged));
    }
    for wanted in EXPORT_FILES {
        let lower = wanted.to_lowercase();
        let hit = entries.iter().find(|(name, _)| name == wanted).or_else(|| {
            entries
                .iter()
                .find(|(name, _)| name.to_lowercase() == lower)
        });
        if let Some((_, path)) = hit
            && let Ok(bytes) = fs::read(path)
        {
            return parse(&bytes);
        }
    }
    if let Some((_, path)) = entries.iter().find(|(name, _)| is_zip(name)) {
        return from_zip(&fs::read(path).map_err(bad_zip)?);
    }
    let mut jsons = entries
        .iter()
        .filter(|(name, _)| name.to_lowercase().ends_with(".json"));
    if let (Some((_, path)), None) = (jsons.next(), jsons.next())
        && let Ok(bytes) = fs::read(path)
    {
        return parse(&bytes);
    }
    Err("No conversations(-NNN).json / MyActivity.json / prod-grok-backend.json (or an export .zip) found in that folder.".into())
}

/// `loadExportData`: the decoded export of a folder, a `.json` file or a `.zip`, with the shards of a sharded export
/// put together. The archive is read in memory; nothing is written.
///
/// # Errors
/// The message for the user. It holds nothing of the export.
pub fn load_export_data(path: &Path) -> Result<Value, String> {
    // Read first and sort out the failure: a check before could be overtaken.
    match fs::read(path) {
        Ok(bytes) if is_zip(&path.to_string_lossy()) => from_zip(&bytes),
        Ok(bytes) => parse(&bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err("That path doesn't exist.".into()),
        Err(_) if path.is_dir() => from_folder(path),
        Err(_) => Err("Couldn't read that file.".into()),
    }
}
