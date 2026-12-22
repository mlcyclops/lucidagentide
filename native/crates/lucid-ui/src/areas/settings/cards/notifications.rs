// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Notifications" card (`secNotifications` in `desktop/renderer/app.ts`, body
//! `attentionSettingsHtml` in `desktop/renderer/attention_bell.ts`): the "Needs you" OS
//! notification switches. The preference is engine-kept (`lucid.attention.v1` in
//! `/api/ui/prefs`), so it is read from and written to the engine. Also holds the switch, radio
//! and note rows the other Appearance cards share (kit candidates).

use egui::{Checkbox, Label, RadioButton, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, ready};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// `ATTENTION_PREFS_KEY` in `desktop/attention.ts`.
const KEY: &str = "lucid.attention.v1";

/// `NOTIFY_KINDS` with `ATTENTION_KIND_LABEL` and `KIND_NOTE`.
const KINDS: [(&str, &str, &str); 4] = [
    (
        "needs-approval",
        "Needs approval",
        "an agent asks to run something only you can allow.",
    ),
    (
        "needs-input",
        "Waiting on you",
        "an agent came up and is ready for its next prompt.",
    ),
    (
        "stuck",
        "Likely stuck",
        "a running tool call shows no activity.",
    ),
    ("done", "Finished", "an agent finished its turn."),
];

/// A `set-toggle` row: a checkbox with a bold one-line title, then its description as a wrapping
/// paragraph. Returns whether the user flipped it this frame.
pub(super) fn switch(ui: &mut Ui, on: &mut bool, title: &str, desc: &str) -> bool {
    let r = ui.add(Checkbox::new(on, RichText::new(title).strong()));
    ui.label(RichText::new(desc).weak());
    r.changed()
}

/// A radio row in the same shape: picking it sets `cur` to `id`.
pub(super) fn radio(
    ui: &mut Ui,
    cur: &mut &'static str,
    id: &'static str,
    title: &str,
    desc: &str,
) {
    let r = ui.add(RadioButton::new(*cur == id, RichText::new(title).strong()));
    ui.label(RichText::new(desc).weak());
    if r.clicked() {
        *cur = id;
    }
}

/// A `set-note`: a weak wrapping paragraph.
pub(super) fn note(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).weak().italics());
}

/// A `pscope-lbl` / `triv-lbl` group label.
pub(super) fn group(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.add(Label::new(RichText::new(text).strong()).truncate());
}

/// The engine-kept UI preference `key` from a `/api/ui/prefs` reply, if stored.
pub(super) fn ui_pref<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get("data")?.get("prefs")?.get(key)?.as_str()
}

/// `AttentionPrefs`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Prefs {
    enabled: bool,
    sound: bool,
    kinds: [bool; 4],
}

impl Prefs {
    /// `parseAttentionPrefs`: any missing or malformed field keeps its default.
    fn parse(raw: Option<&str>) -> Self {
        let o: Value = raw
            .and_then(|r| serde_json::from_str(r).ok())
            .unwrap_or(Value::Null);
        let bool_or = |v: Option<&Value>, d: bool| v.and_then(Value::as_bool).unwrap_or(d);
        let k = o.get("kinds").filter(|k| k.is_object());
        Self {
            enabled: bool_or(o.get("enabled"), true),
            sound: bool_or(o.get("sound"), false),
            kinds: KINDS.map(|(id, _, _)| bool_or(k.and_then(|k| k.get(id)), true)),
        }
    }

    /// `serializeAttentionPrefs`.
    fn serialize(&self) -> String {
        let mut kinds = serde_json::Map::new();
        for ((id, _, _), on) in KINDS.iter().zip(self.kinds) {
            kinds.insert((*id).to_owned(), Value::Bool(on));
        }
        json!({ "enabled": self.enabled, "sound": self.sound, "kinds": kinds }).to_string()
    }
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Notifications {
        prefs: Fetch::new("/api/ui/prefs"),
        save: Call::default(),
        cur: None,
    })
}

#[derive(Debug)]
struct Notifications {
    prefs: Fetch,
    save: Call,
    /// The preference as last read or set (`uiPrefs` mirror).
    cur: Option<Prefs>,
}

impl Card for Notifications {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(Err(why)) = self.save.poll() {
            ctx.toast(
                ToastOpts::new("Could not save the notification settings", why)
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
            );
        }
        let load = self.prefs.poll(ctx);
        let Some(v) = ready(ui, load) else { return };
        let p = self
            .cur
            .get_or_insert_with(|| Prefs::parse(ui_pref(v, KEY)));
        let mut changed = switch(
            ui,
            &mut p.enabled,
            "Show system notifications",
            "LUCID tells you when an agent needs you, even while its window is in the background. Nothing is shown for the agent you are looking at.",
        );
        let enabled = p.enabled;
        ui.add_enabled_ui(enabled, |ui| {
            changed |= switch(
                ui,
                &mut p.sound,
                "Play a sound",
                "the system's notification sound.",
            );
            for ((_, label, desc), on) in KINDS.iter().zip(p.kinds.iter_mut()) {
                changed |= switch(ui, on, label, desc);
            }
        });
        note(
            ui,
            "The Needs you bell in the title bar lists every open item, whatever these switches say. A failed or canceled turn only marks the bell.",
        );
        if changed {
            let body = json!({ "key": KEY, "value": p.serialize() }).to_string();
            self.save.send(ctx, EngineCall::post("/api/ui/prefs", body));
        }
    }
}
