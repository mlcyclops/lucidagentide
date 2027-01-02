// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Named provider accounts (P-ACCT.1, `app.ts` `accountsBlock`, `provAccordion`,
//! `handleAccountAction`): the `/api/accounts` snapshot, the words the block shows, and the
//! drawn block (switch dot, name and identity on one line, parked badge, rename, remove, add).

use std::collections::BTreeMap;

use egui::{Align, Color32, Layout, Response, Role, Sense, Stroke, Ui, WidgetInfo, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, note_rich};
use lucid_ui_kit::parts::{Button, ButtonKind, NoteTone, TextInput, Tone, badge, keyed};
use lucid_ui_kit::type_scale::NOTE;
use serde_json::Value;

use super::auth::{ProviderAuth, truthy};
use crate::areas::AreaCtx;
use crate::areas::settings::form::{COL_GAP, bare_row, icon_btn};

/// One account of a provider (`account_policy.ts` `AccountView`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the engine's JSON flags"
)]
pub struct AccountView {
    /// Account id (`oauth:<identity>`, `key:legacy`, or a stored id).
    pub id: String,
    /// Display name.
    pub name: String,
    /// An OAuth sign-in, not an API key.
    pub oauth: bool,
    /// The one omp uses now.
    pub active: bool,
    /// OAuth identity, humanized.
    pub identity: Option<String>,
    /// Last four of the key.
    pub key_last4: Option<String>,
    /// Parked by LUCID (switchable back).
    pub parked: bool,
    /// The engine allows removing it.
    pub removable: bool,
}

/// The `/api/accounts` snapshot: provider id to its accounts.
pub type Accounts = BTreeMap<String, Vec<AccountView>>;

impl AccountView {
    /// Reads one account object.
    pub fn from_json(v: &Value) -> Self {
        let st = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let fl = |k: &str| v.get(k).is_some_and(truthy);
        Self {
            id: st("id").unwrap_or_default(),
            name: st("name").unwrap_or_default(),
            oauth: v.get("kind").and_then(Value::as_str) == Some("oauth"),
            active: fl("active"),
            identity: st("identity"),
            key_last4: st("keyLast4"),
            parked: fl("parked"),
            removable: fl("removable"),
        }
    }
}

/// Reads a snapshot (the reply's `data`); anything but an object of arrays reads as empty.
pub fn accounts_from_json(v: &Value) -> Accounts {
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, a)| {
                    let list = a
                        .as_array()
                        .map(|a| a.iter().map(AccountView::from_json).collect())
                        .unwrap_or_default();
                    (k.clone(), list)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The dim suffix after the name: the OAuth identity, or `••<last4>` for a key.
pub fn account_suffix(a: &AccountView) -> String {
    if a.oauth {
        a.identity.clone().unwrap_or_default()
    } else {
        a.key_last4
            .as_deref()
            .filter(|l| !l.is_empty())
            .map(|l| format!("\u{2022}\u{2022}{l}"))
            .unwrap_or_default()
    }
}

/// The question asked before removing an account.
pub fn remove_confirm(a: &AccountView) -> String {
    if a.active {
        let what = if a.oauth {
            "disconnect it"
        } else {
            "remove it and its saved key"
        };
        return format!("\"{}\" is the account in use. Really {what}?", a.name);
    }
    if a.oauth {
        format!("Disconnect this account from omp: remove \"{}\"?", a.name)
    } else {
        format!("Remove \"{}\" and its saved key?", a.name)
    }
}

/// The accordion pill `N account(s) · <active name>`; `None` with no accounts (SETTINGS-067).
pub fn account_pill(accts: &[AccountView]) -> Option<String> {
    if accts.is_empty() {
        return None;
    }
    let n = accts.len();
    let mut s = format!("{n} account{}", if n == 1 { "" } else { "s" });
    if let Some(a) = accts.iter().find(|a| a.active) {
        s.push_str(" \u{b7} ");
        s.push_str(&a.name);
    }
    Some(s)
}

/// The card-head status badges (`app.ts` `provStatusBadges`): text and whether it is the ok tone.
pub fn status_badges(p: &ProviderAuth) -> Vec<(String, bool)> {
    let fields_set = p.fields.iter().any(|f| f.set);
    let mut out = Vec::new();
    if p.oauth_active {
        out.push(("OAuth active".to_owned(), true));
    }
    if p.key_set {
        let l4 = p.key_last4.as_deref().unwrap_or("");
        out.push((format!("key \u{2022}\u{2022}{l4}"), false));
    }
    if !p.key_set && fields_set {
        out.push(("configured".to_owned(), false));
    }
    if !p.oauth_active && !p.key_set && !fields_set {
        out.push(("not set".to_owned(), false));
    }
    out
}

/// The placeholder of an extra field (`provCard` `fieldsRows`).
pub fn field_hint(f: &super::auth::ProviderField) -> String {
    if f.secret {
        if f.set {
            format!(
                "saved \u{2022}\u{2022}{} - type to replace",
                f.last4.as_deref().unwrap_or("")
            )
        } else {
            format!("Paste {}\u{2026}", f.env)
        }
    } else {
        f.placeholder.clone().unwrap_or_else(|| f.env.clone())
    }
}

/// The OAuth hint under the list, for a provider that can sign in.
pub fn oauth_hint(p: &ProviderAuth) -> String {
    let lead = if p.oauth_active {
        "Add another account below signs in a second subscription account without signing out this one"
    } else {
        "Connect via OAuth below signs in a subscription account"
    };
    format!(
        "{lead}; it appears here once the sign-in finishes. One account is in use at a time; click its dot to switch."
    )
}

/// The provider's OAuth accounts as one comparable key, the active one starred
/// (`app.ts` `oauthAccountsKey`).
pub fn oauth_accounts_key(views: Option<&Vec<AccountView>>) -> String {
    let mut ids: Vec<String> = views
        .map(|v| {
            v.iter()
                .filter(|a| a.oauth)
                .map(|a| {
                    if a.active {
                        format!("*{}", a.id)
                    } else {
                        a.id.clone()
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    ids.sort();
    ids.join("\n")
}

/// What the user did in the block. `Debug` gives the length of an added key.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AcctAction {
    /// Make this account the active one.
    Switch(String),
    /// Add a key account with this name and key.
    Add {
        /// Its name.
        name: String,
        /// The key; it stays in its field until [`AcctEdit::add_taken`].
        key: String,
    },
    /// Add was clicked with a field empty.
    AddMissing,
    /// Rename an account.
    Rename(String, String),
    /// Remove an account (confirmed).
    Remove(String),
}

impl std::fmt::Debug for AcctAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Switch(id) => f.debug_tuple("Switch").field(id).finish(),
            Self::Add { name, key } => f
                .debug_struct("Add")
                .field("name", name)
                .field("key", &super::hub_ui::Redacted(key.len()))
                .finish(),
            Self::AddMissing => f.write_str("AddMissing"),
            Self::Rename(id, name) => f.debug_tuple("Rename").field(id).field(name).finish(),
            Self::Remove(id) => f.debug_tuple("Remove").field(id).finish(),
        }
    }
}

/// Typing state of the block for the open tile. `Debug` leaves out the typed key.
#[derive(Default)]
pub struct AcctEdit {
    add_name: String,
    add_key: String,
    renaming: Option<(String, String)>,
    removing: Option<String>,
    /// The typed account is being added; the fields are off until the answer.
    adding: bool,
}

impl std::fmt::Debug for AcctEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcctEdit")
            .field("add_name", &self.add_name)
            .field("add_key", &super::hub_ui::Redacted(self.add_key.len()))
            .field("renaming", &self.renaming)
            .field("removing", &self.removing)
            .field("adding", &self.adding)
            .finish()
    }
}

impl AcctEdit {
    /// Forgets everything typed (the tile closed).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether a rename or a removal question is open (Esc closes it first).
    pub fn has_open(&self) -> bool {
        self.renaming.is_some() || self.removing.is_some()
    }

    /// Closes an open rename or removal question.
    pub fn close_open(&mut self) {
        self.renaming = None;
        self.removing = None;
    }

    /// The engine refused the typed account: it stays in its fields.
    pub fn add_refused(&mut self) {
        self.adding = false;
    }

    /// The engine took the typed account: it leaves its fields.
    pub fn add_taken(&mut self) {
        self.add_name.clear();
        self.add_key.clear();
        self.adding = false;
    }
}

/// The switch dot: a named button, filled when active.
fn dot(ui: &mut Ui, ctx: &AreaCtx<'_>, a: &AccountView) -> Response {
    let active = a.active;
    let p = ctx.palette();
    // `.acct-switch`: the 13px dot with 2px around it.
    let (rect, resp) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::click());
    let name = if active {
        "Active: omp is using this account"
    } else {
        "Switch to this account"
    };
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, name));
    let green = p.color("green").unwrap_or(Color32::GREEN);
    let line = p.color("line-strong").unwrap_or(Color32::GRAY);
    let rim = if active {
        ui.painter().circle_filled(rect.center(), 3.3, green);
        green
    } else if resp.hovered() || resp.has_focus() {
        p.color("accent").unwrap_or(line)
    } else {
        line
    };
    ui.painter()
        .circle_stroke(rect.center(), 5.75, Stroke::new(1.5, rim));
    let tip = if active {
        "Active|omp is using this account"
    } else {
        "Switch to this account"
    };
    lucid_ui_kit::widgets::tooltip(resp, tip)
}

/// Draws the account block of `p` (nothing for a provider that can hold no account).
#[expect(
    clippy::too_many_lines,
    reason = "one row per account, then the add row"
)]
pub fn accounts_block(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    p: &ProviderAuth,
    accts: &[AccountView],
    edit: &mut AcctEdit,
) -> Option<AcctAction> {
    if accts.is_empty() && p.env.is_empty() && p.oauth_id.is_empty() {
        return None;
    }
    let l = look(ui.ctx());
    let mut act = None;
    // `.acct-add`: the name and the key share the row with the button.
    let add_w = Button::new("Add account").icon("plus").measure(ui);
    let fields_w = ui.available_width() - add_w - 2.0 * COL_GAP;
    let name_w = (fields_w / 2.0).max(60.0);
    let key_w = name_w;
    let gap = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 6.0;
    for a in accts {
        if let Some((id, text)) = edit.renaming.as_mut().filter(|(id, _)| *id == a.id) {
            let id = id.clone();
            // As wide as the "Account name" field under it (stacked fields share a width).
            let field = TextInput::new(text, "Name").hint("e.g. Work").width(name_w);
            let (_, (save, cancel)) = bare_row(
                ui,
                name_w,
                |ui| ui.add(field),
                |ui| {
                    let save = icon_btn(ui, "check", "Save", ButtonKind::Ok).clicked();
                    (save, ui.add(Button::new("Cancel")).clicked())
                },
            );
            if save {
                let name = text.trim().to_owned();
                if !name.is_empty() && name != a.name {
                    act = Some(AcctAction::Rename(id, name));
                }
            }
            if save || cancel {
                edit.renaming = None;
            }
            continue;
        }
        if edit.removing.as_deref() == Some(a.id.as_str()) {
            let ask = remove_confirm(a);
            row(ui, |ui| {
                if ui.add(Button::new("Cancel")).clicked() {
                    edit.removing = None;
                }
                let ok = Button::new("OK").kind(ButtonKind::Danger);
                if ui.add(ok).clicked() {
                    act = Some(AcctAction::Remove(a.id.clone()));
                    edit.removing = None;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    NOTE.line_label(ui, &ask, l.txt);
                });
            });
            continue;
        }
        keyed(ui, ("acct", &a.id), |ui| {
            row(ui, |ui| {
                let small = |icon, tip| Button::new(tip).icon(icon).icon_size(12.0).glyph(ICO_PAD);
                let trash = small("trash", "Remove this account").kind(ButtonKind::Danger);
                let trash = a.removable.then_some(trash);
                let pen = small("pen", "Rename this account");
                let gap = trash.as_ref().map_or(0.0, |t| t.measure(ui) + COL_GAP);
                // Their room first, the buttons after the switch, so Tab walks the row as it reads.
                let size = vec2(pen.measure(ui) + gap, 20.0);
                let (at, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                if a.parked {
                    badge(ui, "parked", Tone::Neutral);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    if dot(ui, ctx, a).clicked() {
                        act = Some(AcctAction::Switch(a.id.clone()));
                    }
                    let suffix = account_suffix(a);
                    let (style, ink) = if a.active {
                        (NOTE.weight(600.0), l.txt)
                    } else {
                        (NOTE, l.txt_2)
                    };
                    let mut job = style.job(ui.ctx(), &a.name, ink, f32::INFINITY);
                    if !suffix.is_empty() {
                        let text = format!(" \u{b7} {suffix}");
                        job.append(&text, 0.0, style.format(ui.ctx(), l.txt_4));
                    }
                    ui.add(egui::Label::new(job).truncate());
                });
                let order = Layout::left_to_right(Align::Center);
                ui.scope_builder(egui::UiBuilder::new().max_rect(at).layout(order), |ui| {
                    ui.spacing_mut().item_spacing.x = COL_GAP;
                    if ui.add(pen).clicked() {
                        edit.removing = None;
                        edit.renaming = Some((a.id.clone(), a.name.clone()));
                    }
                    if let Some(trash) = trash
                        && ui.add(trash).clicked()
                    {
                        edit.renaming = None;
                        edit.removing = Some(a.id.clone());
                    }
                });
            });
        });
    }
    if !accts.is_empty() {
        ui.add_space(2.0);
    }
    ui.spacing_mut().item_spacing.y = gap;
    if !p.env.is_empty() {
        let hint = format!("Paste {}\u{2026}", p.env);
        let adding = edit.adding;
        let (name, key) = (&mut edit.add_name, &mut edit.add_key);
        let mut entered = false;
        let (_, add) = bare_row(
            ui,
            name_w,
            |ui| {
                if adding {
                    ui.disable();
                }
                let field = TextInput::new(name, "Account name").hint("Name, e.g. Work");
                ui.add(field.width(name_w))
            },
            |ui| {
                // Not the variable's name: the provider's own key field below carries that.
                let field = TextInput::new(key, "Key for the new account").hint(&hint);
                let field = field.secret();
                let typed = ui.add(field.width(key_w));
                entered = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                icon_btn(ui, "plus", "Add account", ButtonKind::Ok).clicked()
            },
        );
        // Enter in the key field adds, as in a form.
        if add || entered {
            let name = edit.add_name.trim().to_owned();
            let key = edit.add_key.trim().to_owned();
            act = Some(if name.is_empty() || key.is_empty() {
                AcctAction::AddMissing
            } else {
                edit.adding = true;
                AcctAction::Add { name, key }
            });
        }
    }
    if p.can_oauth {
        note_rich(ui, NoteTone::Plain, "info", &[Span::T(&oauth_hint(p))]);
    }
    act
}

/// `.acct-ico { padding: 3px 6px }`.
const ICO_PAD: egui::Vec2 = vec2(6.0, 3.0);

/// One row of the block, filled from the right.
fn row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), 20.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.set_min_height(size.y);
        ui.spacing_mut().item_spacing.x = COL_GAP;
        add(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn debug_text_of_an_added_account_gives_the_length_of_its_key() {
        let add = AcctAction::Add {
            name: "Work".to_owned(),
            key: "sk-live-0042".to_owned(),
        };
        let shown = format!("{add:?}");
        assert!(!shown.contains("0042"), "{shown}");
        assert!(
            shown.contains("Work") && shown.contains("12 chars"),
            "{shown}"
        );
    }

    #[test]
    fn snapshot_reads_and_words_match_app_ts() {
        let snap = accounts_from_json(&json!({
            "anthropic": [
                { "id": "oauth:a@x.com", "name": "Work", "kind": "oauth", "active": true, "identity": "a@x.com", "removable": true },
                { "id": "oauth:b@x.com", "name": "Home", "kind": "oauth", "active": false, "parked": true, "removable": true },
                { "id": "key:legacy", "name": "Key", "kind": "key", "active": false, "keyLast4": "1234", "removable": false }
            ]
        }));
        let a = &snap["anthropic"];
        assert_eq!(account_suffix(&a[0]), "a@x.com");
        assert_eq!(account_suffix(&a[1]), "");
        assert_eq!(account_suffix(&a[2]), "\u{2022}\u{2022}1234");
        assert_eq!(account_pill(a).as_deref(), Some("3 accounts \u{b7} Work"));
        assert_eq!(account_pill(&a[1..2]).as_deref(), Some("1 account"));
        assert_eq!(account_pill(&[]), None);
        assert_eq!(
            remove_confirm(&a[0]),
            "\"Work\" is the account in use. Really disconnect it?"
        );
        assert_eq!(
            remove_confirm(&a[1]),
            "Disconnect this account from omp: remove \"Home\"?"
        );
        assert_eq!(remove_confirm(&a[2]), "Remove \"Key\" and its saved key?");
        assert_eq!(oauth_accounts_key(Some(a)), "*oauth:a@x.com\noauth:b@x.com");
        assert_eq!(oauth_accounts_key(None), "");
        assert!(accounts_from_json(&Value::Null).is_empty());
        let p = |v: Value| ProviderAuth::from_json(&v);
        let words = |v: Value| {
            status_badges(&p(v))
                .into_iter()
                .map(|b| b.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(words(json!({})), ["not set"]);
        assert_eq!(
            words(json!({ "oauthActive": true, "keySet": true, "keyLast4": "9z" })),
            ["OAuth active", "key \u{2022}\u{2022}9z"]
        );
        assert_eq!(
            words(json!({ "fields": [{ "env": "AWS_REGION", "set": true }] })),
            ["configured"]
        );
        let f = |v: Value| field_hint(&super::super::auth::ProviderField::from_json(&v));
        assert_eq!(
            f(json!({ "env": "K", "secret": true, "set": true, "last4": "abcd" })),
            "saved \u{2022}\u{2022}abcd - type to replace"
        );
        assert_eq!(f(json!({ "env": "K", "secret": true })), "Paste K\u{2026}");
        assert_eq!(f(json!({ "env": "AWS_REGION" })), "AWS_REGION");
    }
}
