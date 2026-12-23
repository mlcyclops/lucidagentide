// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What can be spoken now (`harness/voice/speech_stream.ts`, `speakable` in
//! `harness/brief/engineering_update.ts`) and the order it is spoken in (`speech_queue.ts`). Pure.

use std::collections::VecDeque;
use std::sync::LazyLock;

use lucid_audio::Playing;
use regex::Regex;

/// Words that end in `.` mid-sentence.
const ABBREVIATIONS: [&str; 25] = [
    "e.g", "i.e", "etc", "vs", "cf", "al", "approx", "est", "mr", "mrs", "ms", "dr", "prof", "sr",
    "jr", "st", "fig", "no", "vol", "ch", "sec", "inc", "ltd", "co", "eg",
];

/// The rewrites of `speakable`, in its order.
static RULES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"(?s)```.*?```", " "),
        (r"`([^`]*)`", "$1"),
        (r"\*\*?([^*]+)\*\*?", "$1"),
        (r"[_~]", " "),
        (r"(?m)^#{1,6}\s+", ""),
        (r"(?i-u:\bPOA&M\b)", "plan of action and milestones"),
        (r"(?-u:\b)AAR(?-u:\b)", "after-action report"),
        (r"(?-u:\b)TTS(?-u:\b)", "text to speech"),
        (r"(?-u:\b)STT(?-u:\b)", "speech to text"),
        (r"(?-u:\b)KG(?-u:\b)", "knowledge graph"),
        (
            r"(?-u:\b)CUI(?-u:\b)",
            "controlled unclassified information",
        ),
        (r"(?i)(?-u:\b)ADR-[0-9]+(?-u:\b)", ""),
        (r"(?-u:\b)P-[A-Z]+(?:\.[A-Za-z0-9]+)*(?-u:\b)", ""),
        (r"(?-u:\b)[A-Z]{2,}-[0-9]+(?-u:\b)", ""),
        (r"#[0-9]+(?-u:\b)", ""),
        (r"(?-u:\b)v?[0-9]+\.[0-9]+(?:\.[0-9]+)*(?-u:\b)", ""),
        (r"\s*[·|•]\s*", ", "),
        (r"\s*[→➜]\s*", " to "),
        (r"\s*/\s*", " "),
        (r"&", " and "),
        (r"\+", " plus "),
        (r"%", " percent"),
        (r"\(\s*[,;/·-]*\s*\)", ""),
        (r"\s+([,.;:!?])", "$1"),
    ]
    .into_iter()
    .filter_map(|(p, to)| Regex::new(p).ok().map(|r| (r, to)))
    .collect()
});

/// `text` as speech reads it: no markdown, code blocks or ticket numbers. Empty when nothing is left.
pub(crate) fn speakable(text: &str) -> String {
    let mut t = text.to_owned();
    for (rule, to) in RULES.iter() {
        if let std::borrow::Cow::Owned(next) = rule.replace_all(&t, *to) {
            t = next;
        }
    }
    // A space after `, . ; :` when something follows, and single spaces.
    let mut out = String::with_capacity(t.len());
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            if !out.ends_with(' ') && !out.is_empty() {
                out.push(' ');
            }
            continue;
        }
        out.push(c);
        if matches!(c, ',' | '.' | ';' | ':') && chars.peek().is_some_and(|n| !n.is_whitespace()) {
            out.push(' ');
        }
    }
    let mut out = out.trim_end().to_owned();
    if !out.is_empty() && !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// Every line made speakable and joined: what one request to the engine carries.
pub(crate) fn clean(text: &str) -> String {
    let mut out = String::new();
    for line in text.split('\n').map(speakable).filter(|l| !l.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&line);
    }
    out
}

/// The first `max` characters.
pub(crate) fn cut(text: &str, max: usize) -> &str {
    text.char_indices()
        .nth(max)
        .map_or(text, |(at, _)| &text[..at])
}

/// Where the settled prose ends: an unclosed code fence is held back.
fn settled_end(buf: &str) -> usize {
    let mut open = None;
    for (at, _) in buf.match_indices("```") {
        open = open.is_none().then_some(at);
    }
    open.unwrap_or(buf.len())
}

/// Offsets just past each complete sentence.
fn sentence_bounds(s: &str) -> Vec<usize> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\n' => out.push(i + 1),
            b'.' | b'!' | b'?' => {
                let mut end = i;
                while b.get(end + 1).is_some_and(|c| b".!?".contains(c)) {
                    end += 1;
                }
                i = end;
                let followed = s[end + 1..].chars().next().is_some_and(char::is_whitespace);
                if followed && !ends_abbreviated(&b[..=end]) {
                    out.push(end + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn ends_abbreviated(upto: &[u8]) -> bool {
    let Some(head) = upto.strip_suffix(b".") else {
        return false;
    };
    let start = head
        .iter()
        .rposition(|c| !c.is_ascii_alphabetic() && *c != b'.')
        .map_or(0, |p| p + 1);
    let word = &head[start..];
    ABBREVIATIONS
        .iter()
        .any(|a| word.eq_ignore_ascii_case(a.as_bytes()))
}

/// The spans of `buf` after `cursor` that can be spoken now, each at least `min` characters, and the
/// new cursor. `flush` speaks whatever remains.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one yes or no about the call"
)]
pub(crate) fn take_chunks(
    buf: &str,
    cursor: usize,
    min: usize,
    flush: bool,
) -> (Vec<String>, usize) {
    let limit = if flush { buf.len() } else { settled_end(buf) };
    let Some(region) = buf.get(cursor..limit).filter(|r| !r.is_empty()) else {
        return (Vec::new(), cursor);
    };
    let mut chunks = Vec::new();
    let mut start = 0;
    for b in sentence_bounds(region) {
        if region[start..b].chars().count() < min {
            continue;
        }
        let span = region[start..b].trim();
        if !span.is_empty() {
            chunks.push(span.to_owned());
        }
        start = b;
    }
    if !flush {
        return (chunks, cursor + start);
    }
    let tail = region[start..].trim();
    if !tail.is_empty() {
        chunks.push(tail.to_owned());
    }
    (chunks, limit)
}

/// Clips held ahead of the speaker.
const PREFETCH: usize = 2;

/// Spans are spoken in the order said; synthesis is one at a time; [`Queue::stop`] drops everything
/// and whatever was in flight (`gen`).
#[derive(Debug, Default)]
pub(crate) struct Queue {
    pending: VecDeque<String>,
    ready: VecDeque<Vec<u8>>,
    playing: Option<Box<dyn Playing>>,
    synthing: bool,
    /// Bumped by every stop and every clip, so a late answer or end is told apart.
    run: u64,
    clip: u64,
}

impl Queue {
    pub(crate) fn say(&mut self, text: String) {
        if !text.is_empty() {
            self.pending.push_back(text);
        }
    }

    /// Silences everything.
    pub(crate) fn stop(&mut self) {
        let run = self.run + 1;
        let clip = self.clip;
        *self = Self {
            run,
            clip,
            ..Self::default()
        };
    }

    pub(crate) fn busy(&self) -> bool {
        self.playing.is_some()
            || !self.ready.is_empty()
            || !self.pending.is_empty()
            || self.synthing
    }

    /// A clip is audible right now.
    pub(crate) fn speaking(&self) -> bool {
        self.playing.is_some()
    }

    /// The next span to synthesize, with the run it belongs to.
    pub(crate) fn next_synth(&mut self) -> Option<(u64, String)> {
        if self.synthing || self.ready.len() >= PREFETCH {
            return None;
        }
        let text = self.pending.pop_front()?;
        self.synthing = true;
        Some((self.run, text))
    }

    /// The engine's audio for the span of `run`. False when that run was stopped meanwhile.
    pub(crate) fn landed(&mut self, run: u64, clip: Vec<u8>) -> bool {
        if run != self.run {
            return false;
        }
        self.synthing = false;
        self.ready.push_back(clip);
        true
    }

    /// The current run, for an answer asked outside the queue.
    pub(crate) fn run(&self) -> u64 {
        self.run
    }

    /// Whether an answer of `run` still counts.
    pub(crate) fn current(&self, run: u64) -> bool {
        run == self.run
    }

    /// The next clip to start, with the number its end is reported under.
    pub(crate) fn next_clip(&mut self) -> Option<(u64, Vec<u8>)> {
        if self.playing.is_some() {
            return None;
        }
        let clip = self.ready.pop_front()?;
        self.clip += 1;
        Some((self.clip, clip))
    }

    pub(crate) fn started(&mut self, playing: Box<dyn Playing>) {
        self.playing = Some(playing);
    }

    /// Clip number `clip` reached its end. True when the queue then has nothing left: the agent has
    /// stopped talking by itself.
    pub(crate) fn ended(&mut self, clip: u64) -> bool {
        if clip != self.clip || self.playing.is_none() {
            return false;
        }
        self.playing = None;
        !self.busy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_codes_and_symbols_are_not_read_out() {
        assert_eq!(
            speakable("## **Done**: see `main.rs` (ADR-0247) → 50% faster, e.g. v2.1 #12"),
            "Done: see main. rs to 50 percent faster, e. g."
        );
        assert_eq!(speakable("```sh\nrm x\n```"), "");
        assert_eq!(clean("# Title\n\n- one"), "Title. - one.");
    }

    #[test]
    fn only_complete_sentences_outside_an_open_fence_are_taken() {
        let buf = "The first sentence is here. Pi is 3.14, e.g. roughly. Then ```ts\nlet x = 1. ";
        let (chunks, cursor) = take_chunks(buf, 0, 24, false);
        assert_eq!(
            chunks,
            ["The first sentence is here.", "Pi is 3.14, e.g. roughly."]
        );
        assert_eq!(take_chunks(buf, cursor, 24, false), (Vec::new(), cursor));
        let (rest, end) = take_chunks(buf, cursor, 180, true);
        assert_eq!(rest, ["Then ```ts\nlet x = 1."]);
        assert_eq!(end, buf.len());
        assert_eq!(cut("äöü", 2), "äö");
    }

    #[test]
    fn a_stop_drops_what_is_queued_and_what_is_still_being_made() {
        let mut q = Queue::default();
        q.say("one".into());
        q.say("two".into());
        let (run, text) = q.next_synth().expect("a span");
        assert_eq!(text, "one");
        assert!(q.next_synth().is_none(), "one request at a time");
        q.stop();
        assert!(!q.busy());
        assert!(!q.landed(run, vec![1]), "audio of a stopped run");
        assert!(q.next_clip().is_none());
    }
}
