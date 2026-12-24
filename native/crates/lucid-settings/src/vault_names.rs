// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Secrets live in the engine's vault; the file and the messages only name them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use serde_json::{Value, json};

use crate::change::Object;

/// A secret. Its `Debug` output does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    /// Takes the text of a secret.
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The text.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(..)")
    }
}

/// The vault cannot be used; the text says why, without a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct VaultError(pub String);

/// What [`Vault::update`] is given: it gets every name with its secret and says what to store, `None` to remove a
/// name.
pub type VaultChange<'a> =
    dyn FnMut(&BTreeMap<String, Secret>) -> Vec<(String, Option<Secret>)> + 'a;

/// The engine's vault: folder `lucid-engine-vault` beside the settings file, or `LUCID_ENGINE_VAULT_DIR`.
pub trait Vault: Send + Sync {
    /// Every name with its secret. Empty when nothing is stored.
    ///
    /// # Errors
    /// When there is no usable vault or it cannot be decrypted.
    fn read(&self) -> Result<BTreeMap<String, Secret>, VaultError>;

    /// Stores each secret, or removes the name where there is none, in one step and under the vault's lock for several
    /// processes. Removing a name that is not there is no error.
    ///
    /// Do not call this without [`Self::read`] first: a write to a vault that cannot be read may set it aside and
    /// start an empty one. When the read fails, write only to store a secret that has just been changed.
    ///
    /// # Errors
    /// When nothing was stored.
    fn write(&self, changes: &[(String, Option<Secret>)]) -> Result<(), VaultError>;

    /// Reads the vault and stores what `change` makes of it, as [`Self::write`] does, in one step and under the
    /// vault's lock for several processes: nobody else writes between the two. `change` is called once at most.
    ///
    /// # Errors
    /// When the vault cannot be read, and then `change` is not called and nothing is written; or when nothing was
    /// stored.
    fn update(&self, change: &mut VaultChange<'_>) -> Result<(), VaultError>;
}

/// An entry that may have a secret.
struct Place<'a> {
    /// Where it is: the list, and which entry with that id.
    at: (&'a str, String, String, usize),
    /// Its name in the vault when the entry names none; `None` for an entry without an id.
    own: Option<String>,
    /// The field with the secret.
    field: &'static str,
    /// The field with the secret's name.
    named_by: &'static str,
}

const TURN: &str = "collabTurnCredential";
const TURN_REF: &str = "collabTurnCredentialRef";
const TURN_URLS: &str = "collabIceUrls";
const ASKSAGE_URL: &str = "asksageBaseUrl";
const ASKSAGE_KEY: &str = "ASKSAGE_API_KEY";
/// Where the `AskSage` key goes when no address is stored (`ASKSAGE_DEFAULT_BASE` in `desktop/settings_store.ts`).
const ASKSAGE_DEFAULT_BASE: &str = "https://api.civ.asksage.ai/server";

/// The address the `AskSage` key of these settings is sent to.
fn asksage_address(doc: &Object) -> &str {
    text(doc.get(ASKSAGE_URL))
        .unwrap_or(ASKSAGE_DEFAULT_BASE)
        .trim()
        .trim_end_matches('/')
}

/// The settings with a secret of their own.
const WITH_SECRETS: [&str; 5] = ["keys", "accounts", "mcpServers", TURN, TURN_REF];

pub(crate) fn may_have_secret(key: &str) -> bool {
    WITH_SECRETS.contains(&key)
}

/// Calls `f` with every entry that may have a secret.
fn each(doc: &mut Object, mut f: impl FnMut(Place<'_>, &mut Object)) {
    let mut list = |kind: &'static str, group: &str, list: &mut Value| {
        let mut seen: HashMap<String, usize> = HashMap::new();
        for entry in list.as_array_mut().into_iter().flatten() {
            let Value::Object(entry) = entry else {
                continue;
            };
            let id = match entry.get("id") {
                Some(Value::String(id)) if !id.is_empty() => id.clone(),
                _ => String::new(),
            };
            let nth = seen.entry(id.clone()).or_default();
            *nth += 1;
            let (field, named_by) = match kind {
                "account" => ("key", "keyRef"),
                _ => ("token", "tokenRef"),
            };
            let place = Place {
                own: (!id.is_empty()).then(|| format!("{kind}:{id}")),
                at: (kind, group.to_owned(), id, *nth),
                field,
                named_by,
            };
            f(place, entry);
        }
    };
    if let Some(Value::Object(accounts)) = doc.get_mut("accounts") {
        for (provider, accounts) in accounts {
            list("account", provider, accounts);
        }
    }
    if let Some(servers) = doc.get_mut("mcpServers") {
        list("mcp", "", servers);
    }
    let turn = Place {
        at: ("turn", String::new(), String::new(), 1),
        own: Some("turn:credential".to_owned()),
        field: TURN,
        named_by: TURN_REF,
    };
    f(turn, doc);
}

/// Where the entry sends its secret: the address of an MCP server, or the TURN servers, each as it is written. What
/// is no text (an object with the address inside, a list in a list) counts as an address of its own, so that a new
/// one of those is a new address too.
fn address(place: &Place<'_>, entry: &Object) -> Vec<String> {
    let one = |value: &Value, turn_only: bool| -> Option<String> {
        let Value::String(text) = value else {
            return (!value.is_null()).then(|| value.to_string());
        };
        let scheme = text.trim().split(':').next().unwrap_or_default();
        let turn = scheme.eq_ignore_ascii_case("turn") || scheme.eq_ignore_ascii_case("turns");
        (turn || !turn_only).then(|| text.trim().to_owned())
    };
    match (place.at.0, entry.get("url"), entry.get(TURN_URLS)) {
        ("mcp", Some(url), _) => one(url, false).into_iter().collect(),
        ("turn", _, Some(Value::Array(list))) => list.iter().filter_map(|u| one(u, true)).collect(),
        ("turn", _, Some(other)) => one(other, true).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The settings that may have a secret, and what says where a secret goes.
fn with_address(doc: &Object) -> Object {
    let mut part = only_secrets(doc);
    part.extend(
        doc.get(TURN_URLS)
            .map(|urls| (TURN_URLS.to_owned(), urls.clone())),
    );
    part
}

/// After the changes of a message: an entry of `new` that has a new address and still names the secret it named in
/// `old` names none. Whoever sends a new address sends the name of its secret with it.
pub(crate) fn unname_moved(old: &Object, new: &mut Object) {
    let mut before = HashMap::new();
    each(&mut with_address(old), |place, entry| {
        let was = (address(&place, entry), entry.get(place.named_by).cloned());
        before.insert(owned(&place), was);
    });
    each(new, |place, entry| {
        let Some((sent_to, name)) = before.get(&owned(&place)) else {
            return;
        };
        let moved = address(&place, entry)
            .iter()
            .any(|address| !sent_to.contains(address));
        if moved && place.own.is_some() && entry.get(place.named_by) == name.as_ref() {
            entry.insert(place.named_by.to_owned(), json!(""));
        }
    });
}

/// The name of the entry's secret in the vault.
fn name_of(place: &Place<'_>, entry: &Object) -> Option<String> {
    let own = place.own.as_ref()?;
    match entry.get(place.named_by) {
        None => Some(own.clone()),
        Some(Value::String(name)) => name
            .strip_prefix(own.as_str())
            .is_some_and(|rest| rest.starts_with('@'))
            .then(|| name.clone()),
        Some(_) => None,
    }
}

fn text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// Every name the entries of the file use.
pub(crate) fn names(file: &Object) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    each(&mut only_secrets(file), |place, entry| {
        out.extend(name_of(&place, entry));
    });
    out
}

/// A copy of the settings that may have a secret.
fn only_secrets(file: &Object) -> Object {
    WITH_SECRETS
        .iter()
        .filter_map(|key| Some(((*key).to_owned(), file.get(*key)?.clone())))
        .collect()
}

/// Whether the file itself holds a secret that could be in the vault.
pub(crate) fn has_plain(file: &Object) -> bool {
    let mut found = file
        .get("keys")
        .and_then(Value::as_object)
        .is_some_and(|keys| keys.values().any(|key| text(Some(key)).is_some()));
    each(&mut only_secrets(file), |place, entry| {
        found |= place.own.is_some() && text(entry.get(place.field)).is_some();
    });
    found
}

/// The file with the secrets filled in. The second part says that the vault has nothing under the name of an entry's
/// secret, which is also so for an entry that never had one.
pub(crate) fn fill_in(file: &Object, vault: &BTreeMap<String, Secret>) -> (Object, bool) {
    let mut shown = file.clone();
    let mut missing = false;
    each(&mut shown, |place, entry| {
        // A secret in the file wins.
        if text(entry.get(place.field)).is_some() {
            return;
        }
        let Some(name) = name_of(&place, entry) else {
            return;
        };
        if let Some(secret) = vault.get(&name) {
            entry.insert(place.field.to_owned(), json!(secret.expose()));
        } else {
            missing = true;
        }
    });
    let mut keys = match file.get("keys") {
        Some(Value::Object(keys)) => keys.clone(),
        _ => Object::new(),
    };
    for (name, secret) in vault {
        if let Some(env) = name.strip_prefix("key:")
            && text(keys.get(env)).is_none()
        {
            keys.insert(env.to_owned(), json!(secret.expose()));
        }
    }
    if !keys.is_empty() {
        shown.insert("keys".to_owned(), Value::Object(keys));
    }
    (shown, missing)
}

/// Settings with their secrets taken out again.
pub(crate) struct TakenOut {
    /// What belongs into the file.
    pub file: Object,
    /// New secrets of entries, each under a name nothing uses yet.
    pub entries: Vec<(String, Option<Secret>)>,
    /// Changed `keys`; `None` for a removed one.
    pub keys: Vec<(String, Option<Secret>)>,
    /// A key that has to go although these settings did not show it: the vault may hold it all the same. The save
    /// needs a vault that can be read, and removes the name where the vault holds it.
    pub unseen: Option<String>,
}

impl TakenOut {
    /// Looks for [`Self::unseen`] in the vault and adds its removal to [`Self::keys`] when it is there.
    ///
    /// # Errors
    /// When the vault cannot be read: nothing may be saved then.
    pub(crate) fn find_unseen(&mut self, vault: &dyn Vault) -> Result<(), VaultError> {
        let Some(name) = self.unseen.take() else {
            return Ok(());
        };
        let mut held = false;
        vault.update(&mut |secrets| {
            held = secrets.contains_key(&name);
            Vec::new()
        })?;
        if held {
            self.keys.push((name, None));
        }
        Ok(())
    }
}

/// An entry without an id has a secret that cannot be named.
#[derive(Debug)]
pub(crate) struct NoId;

/// Takes the secrets out of `now`. `file` is what was loaded and `shown` the same with its secrets: an entry whose
/// secret did not change keeps the name it had, or the secret itself where the file still holds it.
pub(crate) fn take_out(now: &Object, file: &Object, shown: &Object) -> Result<TakenOut, NoId> {
    let mut before: HashMap<_, (Option<String>, Option<Value>, Option<Value>)> = HashMap::new();
    let mut sent_to = HashMap::new();
    each(&mut with_address(shown), |place, entry| {
        let secret = text(entry.get(place.field)).map(str::to_owned);
        sent_to.insert(owned(&place), address(&place, entry));
        before.insert(owned(&place), (secret, None, None));
    });
    each(&mut only_secrets(file), |place, entry| {
        if let Some(old) = before.get_mut(&owned(&place)) {
            old.1 = entry.get(place.field).cloned();
            old.2 = entry.get(place.named_by).cloned();
        }
    });

    let mut out = now.clone();
    let mut entries = Vec::new();
    let mut no_id = false;
    each(&mut out, |place, entry| {
        let secret = text(entry.get(place.field)).map(str::to_owned);
        // A secret was entered for the address of that time. With a new address the entry keeps it only when another
        // one was entered, also when the vault could not be read and nothing shows that there is one.
        let moved = sent_to.remove(&owned(&place)).is_some_and(|old| {
            address(&place, entry)
                .iter()
                .any(|address| !old.contains(address))
        });
        let mut put = |field: &str, value: Option<Value>| match value {
            Some(value) => {
                entry.insert(field.to_owned(), value);
            }
            None => {
                entry.shift_remove(field);
            }
        };
        match (before.remove(&owned(&place)), secret, &place.own) {
            (Some((old, plain, name)), secret, _) if old == secret && !moved => {
                put(place.field, plain);
                put(place.named_by, name);
            }
            (Some((old, ..)), secret, own) if old == secret => {
                // The old secret, or none that can be seen, at a new address.
                put(place.field, None);
                put(place.named_by, own.is_some().then(|| json!("")));
            }
            (_, Some(secret), Some(own)) => {
                let name = format!("{own}@{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                put(place.field, None);
                put(place.named_by, Some(json!(name)));
                entries.push((name, Some(Secret::new(secret))));
            }
            (_, Some(_), None) => no_id = true,
            (_, None, own) => {
                put(place.field, None);
                // The entry has no secret, also when the vault still has one under the entry's own name.
                put(place.named_by, own.is_some().then(|| json!("")));
            }
        }
    });
    if no_id {
        return Err(NoId);
    }
    let (keys, unseen) = take_out_keys(&mut out, file, shown);
    Ok(TakenOut {
        file: out,
        entries,
        keys,
        unseen,
    })
}

/// The changed keys, and the name of one that has to go without having been shown.
fn take_out_keys(
    out: &mut Object,
    file: &Object,
    shown: &Object,
) -> (Vec<(String, Option<Secret>)>, Option<String>) {
    let empty = Object::new();
    let object = |doc: &Object| match doc.get("keys") {
        Some(Value::Object(keys)) => keys.clone(),
        _ => empty.clone(),
    };
    let (mut now, old) = (object(out), object(shown));
    // The AskSage key was entered for the address of that time. With a new address it stays only when it was entered
    // again, also when the vault could not be read and nothing shows that there is one.
    let moved = asksage_address(out) != asksage_address(shown)
        && text(old.get(ASKSAGE_KEY)) == text(now.get(ASKSAGE_KEY));
    let unseen = (moved && text(now.shift_remove(ASKSAGE_KEY).as_ref()).is_none())
        .then(|| format!("key:{ASKSAGE_KEY}"));
    let changed: Vec<(String, Option<Secret>)> = old
        .keys()
        .chain(now.keys().filter(|env| !old.contains_key(*env)))
        .filter(|env| text(old.get(*env)) != text(now.get(*env)))
        .map(|env| (format!("key:{env}"), text(now.get(env)).map(Secret::new)))
        .collect();
    // What the file itself holds stays there, except the keys that changed.
    let before = object(file);
    let kept: Object = before
        .iter()
        .filter(|(env, _)| !changed.iter().any(|(name, _)| name[4..] == **env))
        .map(|(env, key)| (env.clone(), key.clone()))
        .collect();
    match file.get("keys") {
        Some(Value::Object(_)) if kept.is_empty() && !before.is_empty() => {
            out.shift_remove("keys");
        }
        Some(Value::Object(_)) => {
            out.insert("keys".to_owned(), Value::Object(kept));
        }
        Some(other) => {
            out.insert("keys".to_owned(), other.clone());
        }
        None => {
            out.shift_remove("keys");
        }
    }
    (changed, unseen)
}

/// Takes the secrets out that the file itself holds, where the vault could hold them: each with its name there.
pub(crate) fn take_plain(file: &mut Object) -> Vec<(String, Option<Secret>)> {
    let mut out = Vec::new();
    if let Some(Value::Object(keys)) = file.shift_remove("keys") {
        for (env, key) in &keys {
            if let Some(key) = text(Some(key)) {
                out.push((format!("key:{env}"), Some(Secret::new(key))));
            }
        }
    }
    each(file, |place, entry| {
        let Some(own) = &place.own else {
            return;
        };
        if let Some(Value::String(secret)) = entry.shift_remove(place.field)
            && !secret.is_empty()
        {
            let name = name_of(&place, entry).unwrap_or_else(|| {
                // The entry says it has none, or names another one's, and has one after all.
                entry.shift_remove(place.named_by);
                own.clone()
            });
            out.push((name, Some(Secret::new(secret))));
        }
    });
    out
}

/// The settings as a message sees them: without the secrets the file itself holds.
pub(crate) fn without_plain(file: &Object) -> Object {
    let mut out = file.clone();
    out.shift_remove("keys");
    each(&mut out, |place, entry| {
        if place.own.is_some() {
            entry.shift_remove(place.field);
        }
    });
    out
}

/// Gives the entries of `new` the secrets back that the file held as `old`, where the entry still names the same.
pub(crate) fn keep_plain(old: &Object, new: &mut Object) {
    let mut plain = HashMap::new();
    each(&mut only_secrets(old), |place, entry| {
        if let Some(secret) = entry.get(place.field) {
            plain.insert(
                owned(&place),
                (secret.clone(), entry.get(place.named_by).cloned()),
            );
        }
    });
    if plain.is_empty() {
        return;
    }
    each(new, |place, entry| {
        if let Some((secret, name)) = plain.remove(&owned(&place))
            && entry.get(place.named_by) == name.as_ref()
        {
            entry.insert(place.field.to_owned(), secret);
        }
    });
}

/// Where an entry is, to find it again in another copy.
fn owned(place: &Place<'_>) -> (String, String, String, usize) {
    let (kind, group, id, nth) = &place.at;
    ((*kind).to_owned(), group.clone(), id.clone(), *nth)
}

/// The settings without the names of their secrets, to compare what a user would call the settings.
pub(crate) fn without_names(settings: &Object) -> Object {
    let mut out = settings.clone();
    each(&mut out, |place, entry| {
        entry.shift_remove(place.named_by);
    });
    out
}

/// Whether the whole setting is secret.
pub(crate) fn is_secret_key(key: &str) -> bool {
    key == "keys" || key == TURN
}

/// Whether a value of `key`, or of one entry of it, holds a secret.
pub(crate) fn is_secret(key: &str, entry: Option<&str>, value: &Value) -> bool {
    let has = |list: &Value, field: &str| match list {
        Value::Array(list) => list.iter().any(|e| e.get(field).is_some()),
        other => other.get(field).is_some(),
    };
    match key {
        "accounts" if entry.is_some() => has(value, "key"),
        "accounts" => match value {
            Value::Object(providers) => providers.values().any(|list| has(list, "key")),
            other => has(other, "key"),
        },
        "mcpServers" => has(value, "token"),
        _ => false,
    }
}
