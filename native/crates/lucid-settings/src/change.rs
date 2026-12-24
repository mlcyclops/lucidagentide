// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Changes: finding them, sending them in a message, and putting them into the file.

use std::fmt;

use serde_json::{Map, Value, json};

use crate::json::{double, parse, same, same_or_missing, to_line};
use crate::registry::MAPS;
use crate::vault_names;

/// The settings as an object of JSON values.
pub type Object = Map<String, Value>;

/// The largest message body, in bytes.
pub const MAX_BODY: usize = 4 * 1024 * 1024;

/// One changed setting.
#[derive(Clone)]
pub struct Change {
    /// The top-level key.
    pub key: String,
    /// The entry, when `key` is a map and only this entry changes.
    pub entry: Option<String>,
    /// The old value; `None` when the setting was not there.
    pub from: Option<Value>,
    /// The new value; `None` to remove the setting.
    pub to: Option<Value>,
}

/// Without the values: they do not belong in a log.
impl fmt::Debug for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Change({self})")
    }
}

/// The path.
impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.key)?;
        self.entry.as_ref().map_or(Ok(()), |e| write!(f, ".{e}"))
    }
}

/// How the file stands to a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    /// It holds the new value already.
    New,
    /// It holds the old value.
    Old,
    /// It holds something else.
    Other,
}

impl Change {
    /// Whether both change the same setting, or one a map and the other an entry of it.
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        self.key == other.key
            && (self.entry.is_none() || other.entry.is_none() || self.entry == other.entry)
    }

    /// The setting's value in the file. `Err` when the change is to an entry and the file has no map there.
    fn current<'a>(&self, file: &'a Object) -> Result<Option<&'a Value>, ()> {
        let value = file.get(&self.key);
        match (&self.entry, value) {
            (None, _) | (_, None) => Ok(value),
            (Some(entry), Some(Value::Object(map))) => Ok(map.get(entry)),
            _ => Err(()),
        }
    }

    /// Whether the change only moves an entry to the end of its map.
    fn moves(&self) -> bool {
        self.entry.is_some()
            && self.to.is_some()
            && same_or_missing(self.from.as_ref(), self.to.as_ref())
    }

    pub(crate) fn find(&self, file: &Object) -> Found {
        match self.current(file) {
            // An entry that only moves has the same old and new value, and still has to move.
            Ok(now) if same_or_missing(now, self.to.as_ref()) && !self.moves() => Found::New,
            Ok(now) if same_or_missing(now, self.from.as_ref()) => Found::Old,
            _ => Found::Other,
        }
    }

    /// Whether the file holds the new value.
    pub(crate) fn is_in(&self, file: &Object) -> bool {
        self.current(file)
            .is_ok_and(|now| same_or_missing(now, self.to.as_ref()))
    }

    /// Puts the new value into the file, whatever is there. A changed entry goes to the end of its map.
    pub(crate) fn apply(&self, file: &mut Object) {
        let (object, key) = match &self.entry {
            None => (file, &self.key),
            Some(entry) => {
                if !file.get(&self.key).is_some_and(Value::is_object) {
                    if self.to.is_none() {
                        return;
                    }
                    file.insert(self.key.clone(), json!({}));
                }
                let Some(Value::Object(map)) = file.get_mut(&self.key) else {
                    return;
                };
                map.shift_remove(entry);
                (map, entry)
            }
        };
        match &self.to {
            Some(to) => {
                object.insert(key.clone(), to.clone());
            }
            None => {
                object.shift_remove(key);
            }
        }
    }

    fn to_json(&self) -> Value {
        let mut path = vec![json!(self.key)];
        path.extend(self.entry.as_ref().map(|e| json!(e)));
        let mut out = Map::from_iter([("path".to_owned(), Value::Array(path))]);
        for (name, value) in [("from", &self.from), ("to", &self.to)] {
            if let Some(value) = value {
                out.insert(name.to_owned(), value.clone());
            }
        }
        Value::Object(out)
    }
}

/// What turns `old` into `new`, one change per setting.
pub(crate) fn diff(old: &Object, new: &Object) -> Vec<Change> {
    let mut out = Vec::new();
    let whole = |key: &str, from: Option<&Value>, to: Option<&Value>| Change {
        key: key.to_owned(),
        entry: None,
        from: from.cloned(),
        to: to.cloned(),
    };
    for (key, from) in old {
        if !new.contains_key(key) {
            out.push(whole(key, Some(from), None));
        }
    }
    for (key, to) in new {
        let from = old.get(key);
        let empty = Object::new();
        match (from, to) {
            (Some(Value::Object(from)), Value::Object(to)) if MAPS.contains(&key.as_str()) => {
                diff_map(key, from, to, &mut out);
            }
            (None, Value::Object(to)) if MAPS.contains(&key.as_str()) && !to.is_empty() => {
                diff_map(key, &empty, to, &mut out);
            }
            (Some(from), to) if same(from, to) => {}
            (from, to) => out.push(whole(key, from, Some(to))),
        }
    }
    out
}

fn diff_map(key: &str, old: &Object, new: &Object, out: &mut Vec<Change>) {
    let entry = |name: &str, from: Option<&Value>, to: Option<&Value>| Change {
        key: key.to_owned(),
        entry: Some(name.to_owned()),
        from: from.cloned(),
        to: to.cloned(),
    };
    for (name, from) in old {
        if !new.contains_key(name) {
            out.push(entry(name, Some(from), None));
        }
    }
    // Only the order of `sessionModes` means something. The unchanged entries that no longer stand in their old
    // order have moved to the end.
    let mut next_old = (key == "sessionModes").then(|| old.keys().peekable());
    for (name, to) in new {
        let from = old.get(name);
        if !from.is_some_and(|from| same(from, to)) {
            out.push(entry(name, from, Some(to)));
        } else if let Some(names) = &mut next_old
            && !names.any(|old| old == name)
        {
            out.push(entry(name, from, Some(to)));
        }
    }
}

/// A message from a sender.
#[derive(Debug)]
pub(crate) struct Message {
    pub id: String,
    /// Milliseconds since 1970; a whole number.
    pub expires: f64,
    pub changes: Vec<Change>,
    pub credentials: bool,
}

/// The body of a message. One without changes says that keys in the vault changed.
pub(crate) fn message_body(id: &str, expires: i64, changes: &[Change]) -> String {
    let mut message = json!({
        "v": 1,
        "id": id,
        "expires": expires,
        "changes": changes.iter().map(Change::to_json).collect::<Vec<_>>(),
    });
    if changes.is_empty() {
        message["credentials"] = json!(true);
    }
    to_line(&message)
}

/// From here on not every whole number is a double.
const TWO_53: f64 = 9_007_199_254_740_992.0;

/// Reads a message. The error says what is wrong with it, without a value.
pub(crate) fn read_message(body: &[u8]) -> Result<Message, &'static str> {
    if body.len() > MAX_BODY {
        return Err("the message is too large");
    }
    let text = std::str::from_utf8(body).map_err(|_| "the message is not UTF-8")?;
    let parsed = parse(text).map_err(|_| "the message is not JSON this program can hold")?;
    if parsed.half_pair {
        return Err("the message contains half of a surrogate pair");
    }
    let Value::Object(mut message) = parsed.value else {
        return Err("the message is not an object");
    };
    let known = message.get("v").and_then(Value::as_f64) == Some(1.0);
    if !known {
        return Err("another version");
    }
    let Some(Value::String(id)) = message.remove("id") else {
        return Err("the message has no id");
    };
    if !(1..=64).contains(&id.encode_utf16().count()) {
        return Err("the id does not have 1 to 64 characters");
    }
    let expires = match message.get("expires") {
        Some(Value::Number(n)) if double(n).fract() == 0.0 && double(n).abs() < TWO_53 => double(n),
        _ => return Err("expires is not a whole number"),
    };
    let Some(Value::Array(list)) = message.remove("changes") else {
        return Err("changes is not a list");
    };
    let mut changes: Vec<Change> = Vec::with_capacity(list.len());
    let mut seen = Seen::default();
    for change in list {
        let change = read_change(change)?;
        if !seen.add(&change) {
            return Err("two changes name the same setting");
        }
        changes.push(change);
    }
    let credentials = message.get("credentials") == Some(&Value::Bool(true));
    if changes.is_empty() && !credentials {
        return Err("the message changes nothing");
    }
    Ok(Message {
        id,
        expires,
        changes,
        credentials,
    })
}

/// The settings a message has named so far.
#[derive(Default)]
struct Seen(std::collections::HashMap<String, Option<std::collections::HashSet<String>>>);

impl Seen {
    /// False when the change overlaps one that is in already.
    fn add(&mut self, change: &Change) -> bool {
        use std::collections::hash_map::Entry;
        match (self.0.entry(change.key.clone()), &change.entry) {
            (Entry::Vacant(slot), entry) => {
                slot.insert(entry.clone().map(|e| [e].into()));
                true
            }
            (Entry::Occupied(slot), Some(entry)) => slot
                .into_mut()
                .as_mut()
                .is_some_and(|names| names.insert(entry.clone())),
            (Entry::Occupied(_), None) => false,
        }
    }
}

fn read_change(change: Value) -> Result<Change, &'static str> {
    let Value::Object(mut change) = change else {
        return Err("a change is not an object");
    };
    let Some(Value::Array(path)) = change.remove("path") else {
        return Err("a change has no path");
    };
    let mut names = path.into_iter().map(|name| match name {
        Value::String(name) if !name.is_empty() && name != "__proto__" => Ok(name),
        _ => Err("a path element is not a name"),
    });
    let key = names.next().ok_or("a path is empty")??;
    let entry = names.next().transpose()?;
    if names.next().is_some() || (entry.is_some() && !MAPS.contains(&key.as_str())) {
        return Err("a path goes into a setting that changes as a whole");
    }
    Ok(Change {
        key,
        entry,
        from: change.remove("from"),
        to: change.remove("to"),
    })
}

/// Whether a change carries a secret, old or new.
pub(crate) fn carries_secret(change: &Change) -> bool {
    [&change.from, &change.to]
        .into_iter()
        .flatten()
        .any(|value| vault_names::is_secret(&change.key, change.entry.as_deref(), value))
        || vault_names::is_secret_key(&change.key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> Object {
        match value {
            Value::Object(object) => object,
            _ => unreachable!("an object"),
        }
    }

    /// The changes, and that they turn `old` into `new`.
    fn paths(old: Value, new: Value) -> Vec<String> {
        let (mut old, new) = (object(old), object(new));
        let changes = diff(&old, &new);
        for change in &changes {
            change.apply(&mut old);
        }
        assert!(same(&old.into(), &new.into()));
        changes.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_save_sends_the_difference_and_nothing_else() {
        assert_eq!(
            paths(json!({"a": 1, "b": 2}), json!({"b": 2.0, "a": 1})),
            [""; 0]
        );
        assert_eq!(
            paths(json!({"a": 1, "b": 2}), json!({"b": 3, "c": null})),
            ["a", "b", "c"]
        );
        assert_eq!(
            paths(
                json!({"uiPrefs": {"x": 1, "y": 2, "z": 3}}),
                json!({"uiPrefs": {"x": 9, "y": 2, "w": 4}})
            ),
            ["uiPrefs.z", "uiPrefs.x", "uiPrefs.w"]
        );
        assert_eq!(
            paths(json!({}), json!({"uiPrefs": {"x": 1}})),
            ["uiPrefs.x"]
        );
        assert_eq!(paths(json!({}), json!({"uiPrefs": {}})), ["uiPrefs"]);
        assert_eq!(paths(json!({"uiPrefs": {"x": 1}}), json!({})), ["uiPrefs"]);
        assert_eq!(
            paths(json!({"uiPrefs": {"x": 1}}), json!({"uiPrefs": {}})),
            ["uiPrefs.x"]
        );
        assert_eq!(
            paths(
                json!({"embeddings": {"x": 1}}),
                json!({"embeddings": {"x": 2}})
            ),
            ["embeddings"]
        );
    }

    #[test]
    fn a_session_mode_that_moved_to_the_end_is_a_change_and_one_that_stayed_is_not() {
        let old = json!({"sessionModes": {"a": 1, "b": 2, "c": 3}});
        let moved = json!({"sessionModes": {"b": 2, "c": 3, "a": 1}});
        assert_eq!(paths(old.clone(), moved.clone()), ["sessionModes.a"]);
        let mut file = object(old.clone());
        for change in diff(&object(old.clone()), &object(moved.clone())) {
            change.apply(&mut file);
        }
        assert_eq!(to_line(&file.into()), to_line(&moved));
        assert_eq!(
            paths(
                old.clone(),
                json!({"sessionModes": {"a": 9, "b": 2, "c": 3}})
            ),
            ["sessionModes.a"]
        );
        assert_eq!(
            paths(old, json!({"sessionModes": {"b": 2, "c": 3, "d": 4}})),
            ["sessionModes.a", "sessionModes.d"]
        );
        let prefs = |v: Value| json!({"uiPrefs": v});
        assert_eq!(
            paths(
                prefs(json!({"a": 1, "b": 2})),
                prefs(json!({"b": 2, "a": 1}))
            ),
            [""; 0]
        );
    }

    #[test]
    fn an_entry_of_something_that_is_no_map_is_a_third_value() {
        let change = Change {
            key: "uiPrefs".into(),
            entry: Some("a".into()),
            from: None,
            to: Some(json!(1)),
        };
        assert_eq!(change.find(&object(json!({"uiPrefs": [1]}))), Found::Other);
        assert_eq!(change.find(&object(json!({}))), Found::Old);
    }
}
