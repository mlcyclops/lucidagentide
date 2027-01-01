// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/vault/*`: the vault as its routes show it (`desktop/vault_routes.ts` and the three modules beside it). An
//! answer has names, dates and counts. A secret comes in and never goes out; a backup is encrypted.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use hyper::StatusCode;
use jiff::Zoned;
use lucid_session::util::{js_number, js_trim, slice_utf16};
use lucid_settings::change::Object;
use lucid_vault::cred_vault::is_valid_ref;
use lucid_vault::engine_vault::{VaultEntryMeta, is_env_name};
use lucid_vault::vault_backup::{
    LocalMinute, VaultBackupEnvelope, VaultBackupError, backup_file_name, create_vault_backup,
    restore_vault_backup,
};
use lucid_vault::vault_store::{
    CredView, Stored, VaultPut, VaultStore, is_vault_ref, mint_cred_ref, workspace_ref,
};
use lucid_vault::vault_types::{VaultKind, VaultSource};
use lucid_workspace::agent_folder::real_path;
use serde_json::{Map, Value, json};

use super::{Answer, Asked, Routed, SettingsGroup, Stop};
use crate::log::log;
use crate::usage::js;

/// A backup of a few thousand entries is well below this.
const MAX_BACKUP: usize = 16 * 1024 * 1024;

pub(super) fn reply(status: StatusCode, body: &Value) -> Answer {
    Answer::Vault(status, js::stringify(body), None)
}

/// `{ ok: true, data }`.
pub(super) fn ok(data: Value) -> Answer {
    let mut out = Object::new();
    out.insert("ok".to_owned(), true.into());
    out.insert("data".to_owned(), data);
    reply(StatusCode::OK, &out.into())
}

/// `{ ok: false, error }`.
pub(super) fn fail(status: StatusCode, error: &str) -> Answer {
    reply(status, &json!({ "ok": false, "error": error }))
}

pub(super) fn bad(error: &str) -> Answer {
    fail(StatusCode::BAD_REQUEST, error)
}

/// The reason of the vault, which names no secret, cut as the original cuts it.
pub(super) fn cut(error: &impl ToString, at: usize) -> String {
    slice_utf16(&error.to_string(), at).to_owned()
}

fn broken(what: &str, error: &impl ToString) -> Answer {
    let why = format!("{what}{}", cut(error, 240));
    fail(StatusCode::INTERNAL_SERVER_ERROR, &why)
}

fn other_method() -> Answer {
    fail(StatusCode::METHOD_NOT_ALLOWED, "method not allowed")
}

/// The body's members; none for anything else.
pub(super) fn members(body: &[u8]) -> Object {
    match serde_json::from_slice(body) {
        Ok(Value::Object(members)) => members,
        _ => Object::new(),
    }
}

/// `body[key]` when it is text, else "".
pub(super) fn word<'a>(body: &'a Object, key: &str) -> &'a str {
    body.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn number(body: &Object, key: &str) -> Option<f64> {
    body.get(key).and_then(Value::as_f64)
}

fn some(text: &str) -> Option<&str> {
    Some(text).filter(|t| !t.is_empty())
}

/// Names a vault in the log that did not open and was set aside for a write.
fn note(set_aside: Option<PathBuf>) {
    if let Some(kept) = set_aside {
        log(format_args!(
            "settings: a vault that did not open is kept as {}",
            kept.display()
        ));
    }
}

fn stored<T>(written: Stored<T>) -> T {
    note(written.set_aside);
    written.value
}

/// An entry without its secret, as the original writes it.
fn meta(entry: &VaultEntryMeta) -> Value {
    let mut out = Map::new();
    let mut put = |key: &str, value: Option<Value>| {
        if let Some(value) = value {
            out.insert(key.to_owned(), value);
        }
    };
    put("ref", Some(json!(entry.reference)));
    put("label", Some(json!(entry.label)));
    put("kind", Some(json!(entry.kind.as_str())));
    put("source", Some(json!(entry.source.as_str())));
    put("addedAt", Some(json!(entry.added_at)));
    put("updatedAt", Some(json!(entry.updated_at)));
    let workspace = entry.workspace.as_ref();
    put("scope", workspace.map(|w| json!({ "workspace": w })));
    put("envName", entry.env_name.as_ref().map(|n| json!(n)));
    put("host", entry.host.as_ref().map(|h| json!(h)));
    put("rotatedAt", entry.rotated_at.map(Value::from));
    put("expiresAt", entry.expires_at.map(Value::from));
    let days = entry.rotation_interval_days;
    put("rotationIntervalDays", days.map(Value::from));
    put("last4", entry.last4.as_ref().map(|l| json!(l)));
    out.into()
}

/// An entry as the credentials list shows it.
fn view(entry: &CredView) -> Value {
    let mut out = json!({
        "ref": entry.reference,
        "kind": entry.kind.as_str(),
        "label": entry.label,
        "createdAt": entry.created_at,
        "rotatedAt": entry.rotated_at,
    });
    if let Some(last4) = &entry.last4 {
        out["last4"] = json!(last4);
    }
    if let Some(at) = entry.expires_at {
        out["expiresAt"] = at.into();
    }
    if let Some(days) = entry.rotation_interval_days {
        out["rotationIntervalDays"] = days.into();
    }
    out
}

pub(super) fn all(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if asked.method != "GET" {
        return Err(other_method().into());
    }
    let status = group.vault.status();
    let mut shown = json!({ "custody": status.custody.as_str(), "state": status.state.as_str() });
    if let Some(detail) = &status.detail {
        shown["detail"] = json!(detail);
    }
    shown["crypto"] = json!({
        "module": status.crypto.module.as_str(),
        "fips": status.crypto.fips,
        "detail": status.crypto.detail,
        "osFipsPolicy": status.crypto.os_fips_policy,
        "required": status.crypto.required,
    });
    shown["entries"] = json!(status.entries);
    let entries: Vec<_> = group.vault.list().iter().map(meta).collect();
    Ok(ok(json!({ "status": shown, "entries": entries })))
}

/// The name of an entry that was given none: the variable's, or one made of the label that is still free.
fn derived(
    store: &VaultStore,
    env: &str,
    workspace: Option<&str>,
    label: &str,
) -> Result<String, String> {
    if !env.is_empty() {
        return match workspace {
            None => Ok(format!("key:{env}")),
            Some(folder) => {
                workspace_ref(store.vault().crypto(), folder, env).map_err(|e| e.to_string())
            }
        };
    }
    let mut slug = String::new();
    for c in label.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let slug = slug.trim_end_matches('_');
    let slug = some(slug.get(..60).unwrap_or(slug)).unwrap_or("secret");
    let taken: BTreeSet<_> = store.list().into_iter().map(|m| m.reference).collect();
    let first = format!("secret:{slug}");
    let mut names = std::iter::once(first).chain((2..).map(|n| format!("secret:{slug}_{n}")));
    Ok(names
        .find(|name| !taken.contains(name))
        .expect("the names do not end"))
}

pub(super) fn put(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        return Err(other_method().into());
    }
    let body = members(asked.body);
    let value = word(&body, "value");
    let env = js_trim(word(&body, "envName"));
    let label = js_trim(word(&body, "label"));
    let given = word(&body, "ref");
    if value.is_empty() {
        return Err(bad("a value is required").into());
    }
    let Some(kind) = VaultKind::from_name(word(&body, "kind")) else {
        return Err(bad("unknown secret kind").into());
    };
    if !env.is_empty() && !is_env_name(env) {
        return Err(bad("invalid environment variable name").into());
    }
    if given.is_empty() && env.is_empty() && label.is_empty() {
        return Err(bad("a ref, an env name or a label is required").into());
    }
    let folder = some(word(&body, "workspace"));
    let workspace = folder.map(|f| real_path(f).ok().filter(|f| Path::new(f).exists()));
    if workspace == Some(None) {
        return Err(bad("the workspace folder does not exist").into());
    }
    let workspace = workspace.flatten();
    let reference = match some(given) {
        Some(given) => given.to_owned(),
        None => match derived(&group.vault, env, workspace.as_deref(), label) {
            Ok(name) => name,
            Err(e) => return Err(broken("", &e).into()),
        },
    };
    if !is_vault_ref(&reference) {
        return Err(bad("invalid vault ref").into());
    }
    let input = VaultPut {
        label: some(label).or(some(env)),
        workspace: workspace.as_deref(),
        env_name: some(env),
        expires_at: number(&body, "expiresAt"),
        rotation_interval_days: number(&body, "rotationIntervalDays"),
        ..VaultPut::new(&reference, value, kind, VaultSource::Typed)
    };
    group.listen();
    Ok(match group.vault.put(&input).map(stored) {
        Ok(entry) => {
            group.agent.reload_credentials();
            ok(meta(&entry))
        }
        Err(e) => broken("the secret was not stored: ", &e),
    })
}

/// What the dialog of a secret that an agent asks for needs of the vault (`desktop/secret_intake.ts`).
impl SettingsGroup {
    /// The ref a value for `env` or `label` lands under, in `workspace` or for every one.
    pub(crate) fn secret_ref(
        &self,
        env: &str,
        workspace: Option<&str>,
        label: &str,
    ) -> Result<String, String> {
        derived(&self.vault, env, workspace, label)
    }

    /// The entry under `reference`, as it is named to a person: its label and how its value ends.
    pub(crate) fn held_secret(&self, reference: &str) -> Option<String> {
        let held = self
            .vault
            .list()
            .into_iter()
            .find(|m| m.reference == reference)?;
        Some(match held.last4 {
            Some(last4) if !last4.is_empty() => format!("{} (ends in {last4})", held.label),
            _ => held.label,
        })
    }

    /// Stores what the user typed into that dialog, and gives the entry without its value.
    pub(crate) fn store_secret(&self, input: &VaultPut<'_>) -> Result<Value, String> {
        self.listen();
        let entry = stored(self.vault.put(input).map_err(|e| cut(&e, 200))?);
        self.agent.reload_credentials();
        Ok(json!({
            "stored": true, "ref": entry.reference, "kind": entry.kind.as_str(), "label": entry.label,
            "envName": entry.env_name, "last4": entry.last4,
        }))
    }
}

pub(super) fn rotate(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        return Err(other_method().into());
    }
    let body = members(asked.body);
    let (reference, value) = (word(&body, "ref"), word(&body, "value"));
    if !is_vault_ref(reference) {
        return Err(bad("invalid vault ref").into());
    }
    if value.is_empty() {
        return Err(bad("a value is required").into());
    }
    group.listen();
    let rotated = group
        .vault
        .rotate(reference, value, number(&body, "expiresAt"));
    Ok(match rotated {
        Ok(Some(entry)) => {
            group.agent.reload_credentials();
            ok(meta(&entry))
        }
        Ok(None) => fail(StatusCode::NOT_FOUND, "not-found"),
        Err(e) => broken("the secret was not rotated: ", &e),
    })
}

/// Deletes an entry; `failed` begins the answer to one that stays.
fn remove(group: &SettingsGroup, reference: &str, failed: &str) -> Answer {
    match group.vault.delete(reference) {
        Ok(deleted) => {
            if deleted {
                group.agent.reload_credentials();
            }
            ok(json!({ "deleted": deleted }))
        }
        Err(e) => broken(failed, &e),
    }
}

pub(super) fn delete(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        return Err(other_method().into());
    }
    let body = members(asked.body);
    let reference = word(&body, "ref");
    if !is_vault_ref(reference) {
        return Err(bad("invalid vault ref").into());
    }
    Ok(remove(group, reference, "the secret was not deleted: "))
}

/// The passphrase and the rest of the body, or the refusal.
fn with_passphrase(asked: &Asked<'_>) -> Result<Object, Stop> {
    if !asked.post() {
        return Err(other_method().into());
    }
    let whole = asked.body.len() <= MAX_BACKUP;
    let body = whole.then(|| serde_json::from_slice(asked.body).ok());
    let Some(Some(Value::Object(body))) = body else {
        return Err(bad("a JSON body is required").into());
    };
    if word(&body, "passphrase").is_empty() {
        return Err(bad("a passphrase is required").into());
    }
    Ok(body)
}

fn backup_refusal(error: &VaultBackupError, what: &str) -> Answer {
    match error.code() {
        Some("weak-passphrase") => bad(&error.to_string()),
        Some(_) => fail(StatusCode::UNPROCESSABLE_ENTITY, &error.to_string()),
        None => broken(what, error),
    }
}

pub(super) fn backup(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = with_passphrase(asked)?;
    let (envelope, count) = match create_vault_backup(&group.vault, word(&body, "passphrase")) {
        Ok(made) => made,
        Err(e) => return Err(backup_refusal(&e, "the backup was not made: ").into()),
    };
    let now = Zoned::now();
    let part = |n: i8| u32::try_from(n).unwrap_or_default();
    let filename = backup_file_name(LocalMinute {
        year: now.year().into(),
        month: part(now.month()),
        day: part(now.day()),
        hour: part(now.hour()),
        minute: part(now.minute()),
    });
    let file = format!("{:#}", envelope.to_json());
    Ok(ok(
        json!({ "file": file, "filename": filename, "count": count }),
    ))
}

pub(super) fn restore(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let body = with_passphrase(asked)?;
    let envelope = match body.get("file") {
        Some(Value::String(file)) if !file.is_empty() => VaultBackupEnvelope::parse(file),
        Some(file @ (Value::Object(_) | Value::Array(_))) => VaultBackupEnvelope::from_json(file),
        _ => return Err(bad("a backup file is required").into()),
    };
    let restored =
        envelope.and_then(|e| restore_vault_backup(&group.vault, &e, word(&body, "passphrase")));
    Ok(match restored {
        Ok(done) => {
            let counts = done.counts;
            note(done.set_aside);
            if counts.added + counts.updated > 0 {
                group.agent.reload_credentials();
            }
            ok(json!({
                "added": counts.added,
                "updated": counts.updated,
                "skipped": counts.skipped,
            }))
        }
        Err(e) => backup_refusal(&e, "nothing was restored: "),
    })
}

const REQUEST: &[u8] = b"lucid-vault-request-v1\0";

/// What the program that started this one asks of the vault. The request proves that it knows the vault's token, which
/// is not in it, and the answer proves the same in return.
pub(super) fn main_only(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let nonce = asked.vault_nonce.and_then(nonce);
    let (false, Some(nonce)) = (group.vault_token.is_empty(), nonce) else {
        return Err(fail(StatusCode::FORBIDDEN, "forbidden").into());
    };
    let crypto = group.vault.vault().crypto();
    let sign = |before: &[u8], body: &[u8]| {
        let hash = crypto.sha256(body)?;
        let signed = [before, &nonce, &hash].concat();
        let mac = crypto.hmac_sha256(group.vault_token.as_bytes(), &signed)?;
        Ok::<_, lucid_vault::fips_crypto::CryptoError>(hex(&mac))
    };
    let named = format!("{}\0{}\0", asked.method, asked.path);
    let expected = match sign(&[REQUEST, named.as_bytes()].concat(), asked.body) {
        Ok(expected) => expected,
        Err(e) => return Err(broken("", &e).into()),
    };
    if !lucid_base::origin_guard::token_valid(asked.vault_auth, &expected) {
        return Err(fail(StatusCode::FORBIDDEN, "forbidden").into());
    }
    let Answer::Vault(status, body, _) = answer_main(group, asked) else {
        unreachable!("every answer about the vault is one");
    };
    Ok(match sign(&[], &body) {
        Ok(mac) => Answer::Vault(status, body, Some(mac)),
        Err(e) => broken("the reply could not be signed: ", &e),
    })
}

/// 32 bytes in 64 small hex digits.
fn nonce(text: &str) -> Option<Vec<u8>> {
    let digits = text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let pairs = digits.then(|| (0..64).step_by(2).map(|at| text.get(at..at + 2)));
    pairs?
        .map(|pair| u8::from_str_radix(pair?, 16).ok())
        .collect()
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn answer_main(group: &SettingsGroup, asked: &Asked<'_>) -> Answer {
    let name = asked.path.rsplit('/').next().unwrap_or_default();
    match name {
        "status" => {
            let status = group.vault.status();
            return ok(json!({
                "available": status.state.as_str() == "ok",
                "custody": status.custody.as_str(),
                "state": status.state.as_str(),
                "fips": status.crypto.fips,
                "entries": status.entries,
            }));
        }
        "list" => return ok(group.vault.cred_list().iter().map(view).collect()),
        _ if !asked.post() => return other_method(),
        _ => {}
    }
    let body = members(asked.body);
    let reference = word(&body, "ref");
    match name {
        "store" => store(group, &body),
        "rotate" => {
            let secret = word(&body, "secret");
            if !is_valid_ref(reference) {
                return fail(StatusCode::NOT_FOUND, "not-found");
            }
            if secret.is_empty() {
                return bad("empty-secret");
            }
            group.listen();
            let at = number(&body, "expiresAt");
            match group.vault.rotate(reference, secret, at) {
                Ok(Some(entry)) => {
                    group.agent.reload_credentials();
                    ok(view(&CredView::from(&entry)))
                }
                Ok(None) => fail(StatusCode::NOT_FOUND, "not-found"),
                Err(e) => broken("", &e),
            }
        }
        "delete" if !is_valid_ref(reference) => ok(json!({ "deleted": false })),
        "delete" => remove(group, reference, ""),
        "import" => import(group, &body),
        _ => ok(json!(group.clean_up())),
    }
}

fn store(group: &SettingsGroup, body: &Object) -> Answer {
    let secret = word(body, "secret");
    if secret.is_empty() {
        return bad("empty-secret");
    }
    let kind = VaultKind::from_name(word(body, "kind")).unwrap_or(VaultKind::Other);
    let now = js_number(&json!(js::now_ms()));
    let given = some(word(body, "ref")).map(|given| Ok(given.to_owned()));
    let reference = match given.unwrap_or_else(|| mint_cred_ref(kind.as_str(), now)) {
        Ok(name) => name,
        Err(e) => return broken("", &e),
    };
    if !is_valid_ref(&reference) {
        return bad("invalid-ref");
    }
    let input = VaultPut {
        label: some(word(body, "label")),
        host: some(word(body, "host")),
        expires_at: number(body, "expiresAt"),
        rotation_interval_days: number(body, "rotationIntervalDays"),
        ..VaultPut::new(&reference, secret, kind, VaultSource::Typed)
    };
    group.listen();
    match group.vault.put(&input).map(stored) {
        Ok(entry) => {
            group.agent.reload_credentials();
            ok(view(&CredView::from(&entry)))
        }
        Err(e) => broken("", &e),
    }
}

/// Takes over a credential of the store before this vault. The sender deletes its own copy after `verified`.
fn import(group: &SettingsGroup, body: &Object) -> Answer {
    let (reference, value) = (word(body, "ref"), word(body, "value"));
    if !is_valid_ref(reference) || value.is_empty() {
        return bad("a valid ref and a value are required");
    }
    let none = Map::new();
    let legacy = body.get("meta").and_then(Value::as_object);
    let taken = group
        .vault
        .import_legacy_credential(reference, value, legacy.unwrap_or(&none));
    match taken {
        Ok((outcome, _)) => {
            group.agent.reload_credentials();
            ok(json!({ "ref": reference, "outcome": outcome.as_str(), "verified": true }))
        }
        Err(e) => broken("", &e),
    }
}
