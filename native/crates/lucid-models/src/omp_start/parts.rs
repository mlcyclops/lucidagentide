// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which parts a session does without, from the line `native_session.ts` writes to stderr.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

const LINE: &str = "[LUCID] parts ";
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

/// By session.
#[derive(Debug, Clone, Default)]
pub(super) struct Parts(Arc<Mutex<BTreeMap<String, Vec<LeftOut>>>>);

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
        let said = line.strip_prefix(LINE).map(serde_json::from_str::<Value>);
        let Some(Ok(said)) = said else { return };
        let (Some(session), Some(out)) = (said["session"].as_str(), said["out"].as_array()) else {
            return;
        };
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let out = out.iter().map(|part| LeftOut {
            part: text(&part["part"]),
            why: text(&part["why"]),
        });
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.insert(session.to_owned(), out.collect());
    }

    pub(super) fn left_out(&self, session: &str) -> Option<Vec<LeftOut>> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.get(session).cloned()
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
}
