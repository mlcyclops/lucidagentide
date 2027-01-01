// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Vault destinations (Enterprise) card's pure layer (`desktop/renderer/vault_dest_card.ts`
//! and the texts of `vault_dest_ui.ts`): the `/api/vault/destinations` shape, its parser, the
//! summary and status lines, the connector result lines and the save body. No egui, no engine.
//!
//! Nothing here holds a secret value: destinations are names, kinds and non-secret config, and the
//! client secret of an app registration is a vault reference picked from `/api/vault/list`.

use serde_json::{Map, Value, json};

use super::view::{civil, js_num};

/// Section title.
pub const TITLE: &str = "Vault destinations (Enterprise)";
/// Section sub line.
pub const SUB: &str = "Azure Key Vault \u{b7} backup \u{b7} restore";
/// The not-installed banner.
pub const NOT_INSTALLED: &str = "Enterprise add-on not installed. Vault destinations back up this machine's LUCID vault to your organization's own secrets manager (Azure Key Vault, public or Government cloud) and restore from it. They are part of the LUCID enterprise add-on.";
/// Installed, no destinations saved.
pub const EMPTY: &str =
    "No destinations yet. Add your Key Vault below, then Test it before the first push.";
/// The add form's title when adding.
pub const FORM_ADD_TITLE: &str = "Add an Azure Key Vault destination";
/// The note under the add form.
pub const FORM_NOTE: &str = "Destination settings hold no secret. With an app registration, the client secret stays in this machine's vault and is handed to the connector only for the call. AWS Secrets Manager, Google Secret Manager and HashiCorp Vault destinations are not available in this add-on version yet.";
/// The ref picker's first option when the vault has entries.
pub const PICK_REF: &str = "Pick the vault entry holding the client secret";
/// The ref picker's only option when the vault is empty.
pub const NO_REFS: &str = "The vault has no entries yet: add the client secret to the vault first";
/// The auto-backup checkbox (row and form).
pub const AUTO_LABEL: &str = "Auto-backup new secrets to this destination";
/// A connector call that got no answer.
pub const NO_ANSWER: &str = "No answer.";
/// The remove confirmation body.
pub const REMOVE_DESC: &str =
    "LUCID forgets this destination. Nothing is deleted at the destination itself.";
/// The push confirmation title.
pub const PUSH_TITLE: &str = "Push every vault entry?";

/// Cloud ids and labels, in the select's order.
pub const CLOUDS: [(&str, &str); 2] = [
    ("public", "Azure public cloud"),
    ("usgov", "Azure Government"),
];
/// Auth ids and labels, in the select's order.
pub const AUTHS: [(&str, &str); 3] = [
    ("azure-cli", "Azure CLI sign-in (az login)"),
    ("managed-identity", "Managed identity"),
    ("client-secret", "App registration + client secret"),
];
const KINDS: [(&str, &str); 4] = [
    ("azure-kv", "Azure Key Vault"),
    ("aws-sm", "AWS Secrets Manager"),
    ("gcp-sm", "Google Secret Manager"),
    ("hashicorp-vault", "HashiCorp Vault"),
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MAX_DATE_MS: f64 = 8.64e15;

fn label_of<'a>(table: &[(&str, &'a str)], id: &str) -> Option<&'a str> {
    table.iter().find(|(k, _)| *k == id).map(|(_, l)| *l)
}

/// A destination kind's label; the id itself when unknown.
pub fn kind_label(kind: &str) -> &str {
    label_of(&KINDS, kind).unwrap_or(kind)
}

/// A destination's last auto-backup outcome (`AutoBackupStatus`).
#[derive(Debug, Clone, PartialEq)]
pub struct DestAutoBackup {
    /// When it ran, epoch milliseconds.
    pub at: f64,
    /// Whether it succeeded.
    pub ok: bool,
    /// How many entries it pushed.
    pub pushed: f64,
    /// The engine's value-free detail.
    pub detail: String,
}

/// One stored destination (`DestRow`): non-secret settings only.
#[derive(Debug, Clone, PartialEq)]
pub struct DestRow {
    /// Destination id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Kind id (`azure-kv`, ...).
    pub kind: String,
    /// Non-secret config, string members only, in key order.
    pub config: Vec<(String, String)>,
    /// Auto-backup is on.
    pub auto_backup: bool,
    /// Added, epoch milliseconds.
    pub added_at: f64,
    /// Last auto-backup outcome, when one ran.
    pub last_auto_backup: Option<DestAutoBackup>,
}

impl DestRow {
    /// A config member.
    pub fn conf(&self, key: &str) -> Option<&str> {
        self.config
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
}

/// The add-on status (`addon`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addon {
    /// The kms connector is installed.
    pub installed: bool,
    /// The add-on seam's note.
    pub note: String,
    /// Connector version, when installed and known.
    pub version: Option<String>,
}

/// The `/api/vault/destinations` payload (`DestinationsData`).
#[derive(Debug, Clone, PartialEq)]
pub struct DestinationsData {
    /// Add-on status.
    pub addon: Addon,
    /// Stored destinations, in the engine's order.
    pub destinations: Vec<DestRow>,
}

/// One entry the client-secret picker offers (`VaultRefOption`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultRefOption {
    /// Vault reference.
    pub reference: String,
    /// Label.
    pub label: String,
}

fn str_at<'a>(o: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    o.get(k).and_then(Value::as_str)
}

fn num_at(o: &Map<String, Value>, k: &str) -> Option<f64> {
    o.get(k).and_then(Value::as_f64)
}

/// Narrow `/api/vault/destinations`'s `data`; `None` when it is not the expected shape.
pub fn parse_destinations(data: &Value) -> Option<DestinationsData> {
    let data = data.as_object()?;
    let addon = data.get("addon")?.as_object()?;
    let addon = Addon {
        installed: addon.get("installed") == Some(&Value::Bool(true)),
        note: str_at(addon, "note").unwrap_or("").to_owned(),
        version: str_at(addon, "version").map(str::to_owned),
    };
    let raw = data.get("destinations")?.as_array()?;
    let mut destinations = Vec::with_capacity(raw.len());
    for d in raw {
        let d = d.as_object()?;
        let config = d
            .get("config")
            .and_then(Value::as_object)
            .map(|c| {
                c.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        let last_auto_backup =
            d.get("lastAutoBackup")
                .and_then(Value::as_object)
                .map(|l| DestAutoBackup {
                    at: num_at(l, "at").unwrap_or(f64::NAN),
                    ok: l.get("ok") == Some(&Value::Bool(true)),
                    pushed: num_at(l, "pushed").unwrap_or(0.0),
                    detail: str_at(l, "detail").unwrap_or("").to_owned(),
                });
        destinations.push(DestRow {
            id: str_at(d, "id")?.to_owned(),
            name: str_at(d, "name").unwrap_or("").to_owned(),
            kind: str_at(d, "kind").unwrap_or("").to_owned(),
            config,
            auto_backup: d.get("autoBackup") == Some(&Value::Bool(true)),
            added_at: num_at(d, "addedAt").unwrap_or(f64::NAN),
            last_auto_backup,
        });
    }
    Some(DestinationsData {
        addon,
        destinations,
    })
}

/// The picker options from `/api/vault/list`'s `data.entries` (none when unreadable).
pub fn parse_refs(data: &Value) -> Vec<VaultRefOption> {
    data.get("entries")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let e = e.as_object()?;
                    Some(VaultRefOption {
                        reference: str_at(e, "ref")?.to_owned(),
                        label: str_at(e, "label").unwrap_or("").to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A picker option's text: `label (ref)`, or the ref when the label is empty or the ref.
pub fn ref_option_label(r: &VaultRefOption) -> String {
    if r.label.is_empty() || r.label == r.reference {
        r.reference.clone()
    } else {
        format!("{} ({})", r.label, r.reference)
    }
}

/// `toLocaleString` with `dateStyle: "medium", timeStyle: "short"`, en-US in UTC
/// (`Nov 1, 2026, 1:05 PM`).
pub fn when(ms: f64) -> String {
    if !ms.is_finite() || ms.abs() > MAX_DATE_MS {
        return "Invalid Date".into();
    }
    let (y, m, d) = civil(ms);
    let min_of_day = (ms.rem_euclid(86_400_000.0) / 60_000.0).floor();
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0..1440 after rem_euclid and floor"
    )]
    let min_of_day = min_of_day as u32;
    let (h, mi) = (min_of_day / 60, min_of_day % 60);
    let ampm = if h < 12 { "AM" } else { "PM" };
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    format!("{} {d}, {y}, {h12}:{mi:02} {ampm}", MONTHS[m - 1])
}

/// The one-line summary under a destination's name (`destSummary`).
pub fn dest_summary(d: &DestRow) -> String {
    let mut parts: Vec<String> = if d.kind == "azure-kv" {
        let lab = |table: &[(&str, &'static str)], k: &str| {
            let v = d.conf(k).unwrap_or("");
            label_of(table, v).unwrap_or(v).to_owned()
        };
        vec![
            d.conf("vaultName").unwrap_or("").to_owned(),
            lab(&CLOUDS, "cloud"),
            lab(&AUTHS, "auth"),
        ]
    } else {
        d.config.iter().map(|(k, v)| format!("{k} {v}")).collect()
    };
    parts.retain(|p| !p.is_empty());
    parts.push(format!("added {}", when(d.added_at)));
    parts.join(" \u{b7} ")
}

/// The auto-backup status line, or "" when it is off and never ran (`autoBackupLine`).
pub fn auto_backup_line(d: &DestRow) -> String {
    match &d.last_auto_backup {
        None if d.auto_backup => {
            "Auto-backup on: new and rotated secrets are pushed right after they are saved.".into()
        }
        None => String::new(),
        Some(l) if l.ok => format!(
            "Last auto-backup {}: {} pushed.",
            when(l.at),
            js_num(l.pushed)
        ),
        Some(l) => format!("Last auto-backup {} failed: {}", when(l.at), l.detail),
    }
}

/// The error state's line.
pub fn load_error(error: &str) -> String {
    if error.is_empty() {
        "Couldn't read the vault destinations.".into()
    } else {
        format!("Couldn't read the vault destinations: {error}")
    }
}

/// The note above destinations saved while the add-on was installed.
pub fn stale_note(n: usize) -> String {
    let one = n == 1;
    format!(
        "{n} destination{} saved while the add-on was installed. {} nothing until the add-on is back; you can remove {}.",
        if one { " was" } else { "s were" },
        if one { "It does" } else { "They do" },
        if one { "it" } else { "them" },
    )
}

/// The installed banner.
pub fn installed_banner(version: Option<&str>) -> String {
    let v = version
        .filter(|v| !v.is_empty())
        .map(|v| format!(" (kms connector {v})"))
        .unwrap_or_default();
    format!(
        "Enterprise add-on installed{v}. Secrets go from this machine's vault to your secrets manager through the add-on, named lucid-<ref> and tagged with the ref, kind and date added."
    )
}

/// The remove confirmation title.
pub fn remove_title(name: &str) -> String {
    format!("Remove \"{name}\"?")
}

/// The push confirmation body.
pub fn push_desc(entries: usize, name: &str) -> String {
    format!(
        "Sends all {entries} entr{} in this machine's vault to \"{name}\". Entries LUCID pushed before get a new version there.",
        if entries == 1 { "y" } else { "ies" }
    )
}

/// The edit form's title.
pub fn edit_title(name: &str) -> String {
    format!("Edit \"{name}\"")
}

/// The save success toast body.
pub fn saved_desc(name: &str) -> String {
    format!("Use Test to check sign-in and reach \"{name}\" before the first push.")
}

/// The pull toast body.
pub fn pulled_desc(added: f64, updated: f64, name: &str) -> String {
    format!(
        "{} added and {} updated from \"{name}\".",
        js_num(added),
        js_num(updated)
    )
}

fn arr<'a>(d: &'a Value, k: &str) -> &'a [Value] {
    d.get(k)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn s<'a>(d: &'a Value, k: &str) -> &'a str {
    d.get(k).and_then(Value::as_str).unwrap_or("")
}

fn n(d: &Value, k: &str) -> f64 {
    d.get(k).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Whether a connector reply says `ok`.
pub fn reply_ok(d: &Value) -> bool {
    d.get("ok") == Some(&Value::Bool(true))
}

/// The check result line (`{ ok, detail }`).
pub fn check_text(d: &Value) -> String {
    s(d, "detail").to_owned()
}

/// The push result line (`pushText`).
pub fn push_text(d: &Value) -> String {
    let pushed = arr(d, "pushed").len();
    let skipped = arr(d, "skipped");
    let skip = if skipped.is_empty() {
        String::new()
    } else {
        let list: Vec<String> = skipped
            .iter()
            .map(|x| format!("{} ({})", s(x, "ref"), s(x, "reason")))
            .collect();
        format!(" Skipped {}: {}.", skipped.len(), list.join("; "))
    };
    format!(
        "{} {pushed} entr{}.{skip} {}",
        if reply_ok(d) {
            "Pushed"
        } else {
            "Push stopped after"
        },
        if pushed == 1 { "y" } else { "ies" },
        s(d, "detail")
    )
}

/// The contents result line (`listText`).
#[expect(
    clippy::float_cmp,
    reason = "JS truthiness and === 1 on a count the route sends as an integer"
)]
pub fn list_text(d: &Value) -> String {
    if !reply_ok(d) {
        return s(d, "detail").to_owned();
    }
    let items = arr(d, "items");
    let count = |state: &str| items.iter().filter(|i| s(i, "local") == state).count();
    let unmapped = n(d, "unmapped");
    let other = if unmapped == 0.0 {
        String::new()
    } else {
        let one = unmapped == 1.0;
        format!(
            " {} other secret{} there {} not written by LUCID and {} left alone.",
            js_num(unmapped),
            if one { "" } else { "s" },
            if one { "was" } else { "were" },
            if one { "is" } else { "are" },
        )
    };
    format!(
        "{} LUCID entr{} there: {} not on this machine, {} newer there than here.{other}",
        items.len(),
        if items.len() == 1 { "y" } else { "ies" },
        count("missing"),
        count("older"),
    )
}

/// The pull result line, and the (added, updated) counts when it changed anything.
pub fn pull_text(d: &Value) -> (String, Option<(f64, f64)>) {
    if !reply_ok(d) {
        return (s(d, "detail").to_owned(), None);
    }
    let (a, u) = (n(d, "added"), n(d, "updated"));
    let line = format!(
        "Added {}, updated {}, unchanged {}, kept {} newer here. {}",
        js_num(a),
        js_num(u),
        js_num(n(d, "unchanged")),
        js_num(n(d, "skipped")),
        s(d, "detail")
    );
    (line, (a + u > 0.0).then_some((a, u)))
}

/// What the add / edit form holds. Every field is a non-secret setting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DestForm {
    /// The destination being edited; empty when adding.
    pub id: String,
    /// Name.
    pub name: String,
    /// Key Vault name.
    pub vault: String,
    /// Index into [`CLOUDS`].
    pub cloud: usize,
    /// Index into [`AUTHS`].
    pub auth: usize,
    /// Tenant id or domain.
    pub tenant: String,
    /// Application (client) id.
    pub client: String,
    /// The picked vault reference of the client secret; empty when none is picked.
    pub secret_ref: String,
    /// Auto-backup new secrets.
    pub auto_backup: bool,
}

impl DestForm {
    /// The form filled from a stored destination (`fillForm`).
    pub fn from_row(d: &DestRow) -> Self {
        let idx = |table: &[(&str, &str)], k: &str, default: &str| {
            let v = d.conf(k).unwrap_or(default);
            table.iter().position(|(id, _)| *id == v).unwrap_or(0)
        };
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            vault: d.conf("vaultName").unwrap_or("").to_owned(),
            cloud: idx(&CLOUDS, "cloud", "public"),
            auth: idx(&AUTHS, "auth", "azure-cli"),
            tenant: d.conf("tenantId").unwrap_or("").to_owned(),
            client: d.conf("clientId").unwrap_or("").to_owned(),
            secret_ref: d.conf("clientSecretRef").unwrap_or("").to_owned(),
            auto_backup: d.auto_backup,
        }
    }

    /// Whether the client id and secret picker show (`syncAuthFields`).
    pub fn client_secret_auth(&self) -> bool {
        self.auth_id() == "client-secret"
    }

    fn auth_id(&self) -> &'static str {
        AUTHS.get(self.auth).map_or("azure-cli", |a| a.0)
    }

    /// The `/api/vault/destinations/save` body (`save`): trimmed fields, the tenant when set, the
    /// client id and secret ref only for client-secret auth, the id only when editing.
    pub fn save_body(&self) -> Value {
        let auth = self.auth_id();
        let mut config = Map::new();
        config.insert("vaultName".into(), self.vault.trim().into());
        config.insert(
            "cloud".into(),
            CLOUDS.get(self.cloud).map_or("public", |c| c.0).into(),
        );
        config.insert("auth".into(), auth.into());
        let mut opt = |k: &str, v: &str| {
            if !v.trim().is_empty() {
                config.insert(k.into(), v.trim().into());
            }
        };
        opt("tenantId", &self.tenant);
        if auth == "client-secret" {
            opt("clientId", &self.client);
            opt("clientSecretRef", &self.secret_ref);
        }
        let mut body = json!({
            "name": self.name.trim(),
            "kind": "azure-kv",
            "config": config,
            "autoBackup": self.auto_backup,
        });
        let id = self.id.trim();
        if !id.is_empty()
            && let Some(o) = body.as_object_mut()
        {
            o.insert("id".into(), id.into());
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_body_drops_client_fields_unless_client_secret() {
        let mut f = DestForm {
            name: " Team ".into(),
            vault: "fake-kv".into(),
            client: "fake-client".into(),
            secret_ref: "key:fake".into(),
            ..DestForm::default()
        };
        let b = f.save_body();
        assert_eq!(b["name"], "Team");
        assert!(b.get("id").is_none());
        assert!(b["config"].get("clientId").is_none());
        f.auth = 2;
        f.id = "dest-1".into();
        let b = f.save_body();
        assert_eq!(b["config"]["clientSecretRef"], "key:fake");
        assert_eq!(b["id"], "dest-1");
    }

    #[test]
    fn when_formats_utc() {
        assert_eq!(when(0.0), "Jan 1, 1970, 12:00 AM");
        assert_eq!(when(f64::NAN), "Invalid Date");
    }
}
