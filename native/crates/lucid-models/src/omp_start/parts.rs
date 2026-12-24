// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which parts a session does without, from the line `native_session.ts` writes to stderr, and which
//! names of the user's files, from the lines of `dotenv_read.ts`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;

const PARTS: &str = "[LUCID] parts ";
const NAMES: &str = "[LUCID] env ";
/// Of a line that has not ended yet.
const LONGEST: usize = 64 * 1024;

/// A part of a session that is not there.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LeftOut {
    /// The name of its file in `harness/omp`, without `.ts`.
    pub part: String,
    /// Why, in the words of the error.
    pub why: String,
}

#[derive(Debug, Default)]
struct Told {
    /// By session.
    parts: BTreeMap<String, Vec<LeftOut>>,
    /// By file.
    names: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, Default)]
pub(super) struct Parts(Arc<Mutex<Told>>);

impl Parts {
    /// Take the lines out of what `then` gets, which is everything.
    pub(super) fn listen(
        &self,
        then: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Box<dyn Fn(&str) + Send + Sync> {
        let told = self.clone();
        let line = Mutex::new(String::new());
        Box::new(move |text| {
            {
                let mut line = line.lock().unwrap_or_else(PoisonError::into_inner);
                for piece in text.split_inclusive('\n') {
                    if line.len() + piece.len() <= LONGEST {
                        line.push_str(piece);
                    }
                    if piece.ends_with('\n') {
                        told.read(&line);
                        line.clear();
                    }
                }
            }
            then(text);
        })
    }

    fn read(&self, line: &str) {
        let after = |start: &str| {
            let said = line.strip_prefix(start)?;
            serde_json::from_str::<Value>(said).ok()
        };
        if let Some(said) = after(NAMES)
            && let (Some(file), Some(names)) = (said["file"].as_str(), said["names"].as_array())
        {
            let names = names.iter().filter_map(Value::as_str).map(str::to_owned);
            let mut told = self.told();
            told.names.entry(file.to_owned()).or_default().extend(names);
        }
        let Some(said) = after(PARTS) else { return };
        let (Some(session), Some(out)) = (said["session"].as_str(), said["out"].as_array()) else {
            return;
        };
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let out = out.iter().map(|part| LeftOut {
            part: text(&part["part"]),
            why: text(&part["why"]),
        });
        self.told().parts.insert(session.to_owned(), out.collect());
    }

    fn told(&self) -> MutexGuard<'_, Told> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn left_out(&self, session: &str) -> Option<Vec<LeftOut>> {
        self.told().parts.get(session).cloned()
    }

    pub(super) fn names_left_out(&self) -> BTreeMap<String, BTreeSet<String>> {
        self.told().names.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_in_pieces_among_others_is_read_and_everything_is_handed_on() {
        let parts = Parts::default();
        let all = Arc::new(Mutex::new(String::new()));
        let copy = Arc::clone(&all);
        let listen = parts.listen(Box::new(move |text| {
            copy.lock().expect("copy").push_str(text);
        }));
        let pieces = [
            "noise\n[LUCID] par",
            "ts {\"session\":\"s\",\"out\":[{\"part\":\"a\",",
            "\"why\":\"late\"}]}\nmore",
            "[LUCID] parts {\"session\":\"t\",\"out\":[]}\n[LUCID] parts {\n",
        ];
        for piece in pieces {
            listen(piece);
        }
        let late = LeftOut {
            part: "a".into(),
            why: "late".into(),
        };
        assert_eq!(parts.left_out("s"), Some(vec![late]));
        assert_eq!(parts.left_out("t"), None, "in the middle of a line");
        listen(&"x".repeat(LONGEST * 2));
        listen("\n[LUCID] parts {\"session\":\"t\",\"out\":[]}\n");
        assert_eq!(parts.left_out("t"), Some(vec![]));
        assert!(all.lock().expect("all").starts_with(&pieces.concat()));
    }

    #[test]
    fn the_names_left_out_of_a_file_are_told_by_file() {
        let parts = Parts::default();
        let listen = parts.listen(Box::new(|_| {}));
        assert!(parts.names_left_out().is_empty());
        listen(
            "\n[LUCID] env {\"file\":\"/a/.env\",\"names\":[\"X\",\"Y\"]}\n[LUCID] env {\"file\":1}\n",
        );
        listen("[LUCID] env {\"file\":\"/a/.env\",\"names\":[\"Y\",\"Z\"]}\n");
        listen("[LUCID] env {\"file\":\"/b/.env\",\"names\":[\"X\",2]}\n");
        let names = |all: &[&str]| all.iter().map(ToString::to_string).collect();
        let wanted = BTreeMap::from([
            ("/a/.env".to_owned(), names(&["X", "Y", "Z"])),
            ("/b/.env".to_owned(), names(&["X"])),
        ]);
        assert_eq!(parts.names_left_out(), wanted);
    }
}
