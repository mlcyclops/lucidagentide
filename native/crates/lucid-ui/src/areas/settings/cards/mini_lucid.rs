// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Mini Lucid" card (`secMiniLucid` in `desktop/renderer/app.ts`, body `miniLucidCardHtml`
//! in `desktop/renderer/mini_lucid.ts`, `suggestToggleHtml` in `lucid_suggest.ts`).
//! "Lucid may suggest things" is engine-kept (`lucid.suggest.enabled` in `/api/ui/prefs`). The
//! show switch, presence, size and the picture opt-out (`pictureToggleHtml`, `screen_shot.ts`,
//! read by Ask Lucid) are kept in the UI preferences under their renderer keys.

use egui::Ui;
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, ready, refusal};
use super::super::form::{lead, note};
use super::notifications::{group, radio, switch, ui_pref};
use super::{Card, CardReq, keep};
use crate::areas::ask_lucid::screen::{PICTURE_KEY, picture_enabled};
use crate::areas::{AreaCtx, EngineCall};

/// `SUGGEST_ENABLED_KEY`.
const SUGGEST_KEY: &str = "lucid.suggest.enabled";
/// `MASCOT_HIDDEN_KEY`, `MINI_PRESENCE_KEY` and `MASCOT_SIZE_KEY` of `mini_lucid.ts`.
const HIDDEN_KEY: &str = "lucid.mascot.hidden";
const PRESENCE_KEY: &str = "lucid.mini.presence";
const SIZE_KEY: &str = "lucid.mascot.size";

/// The stored choice `key` among `all`, else the first of them.
fn kept(ctx: &AreaCtx<'_>, key: &str, all: &[(&'static str, &str, &str)]) -> &'static str {
    let raw = ctx.prefs().get(key);
    let found = all.iter().find(|x| raw.as_deref() == Some(x.0));
    found.map_or(all[0].0, |x| x.0)
}

/// `MINI_PRESENCES` with `MINI_PRESENCE_LABEL` and `MINI_PRESENCE_DESC`.
const PRESENCES: [(&str, &str, &str); 3] = [
    (
        "off",
        "Off",
        "He stays away, except in the LUCID Agent role where he lives.",
    ),
    (
        "sometimes",
        "Sometimes",
        "He drops by on a new session now and then. Double-click him and he leaves.",
    ),
    (
        "always",
        "Always",
        "He is on the prompt bar in every session.",
    ),
];

/// `MASCOT_SIZES` with `MASCOT_SIZE_LABEL` and `MASCOT_SIZE_DESC`.
const SIZES: [(&str, &str, &str); 2] = [
    (
        "small",
        "Small",
        "Mini Lucid's size, on the prompt bar and in the Arcade.",
    ),
    ("large", "Large (classic)", "The original, twice as big."),
];

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(MiniLucid {
        prefs: Fetch::new("/api/ui/prefs"),
        save: Call::default(),
        suggest: None,
    })
}

#[derive(Debug)]
struct MiniLucid {
    prefs: Fetch,
    save: Call,
    /// `suggestEnabled`, once read from the engine.
    suggest: Option<bool>,
}

impl Card for MiniLucid {
    fn reopen(&mut self) -> bool {
        self.prefs = Fetch::new("/api/ui/prefs");
        self.save = Call::default();
        self.suggest = None;
        true
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(why) = self.save.poll().as_ref().and_then(refusal) {
            // Back to what the engine has.
            self.suggest = None;
            self.prefs.reload(ctx);
            ctx.toast(
                lucid_ui_kit::widgets::ToastOpts::new("Could not save the suggestion setting", why)
                    .tone(lucid_ui_kit::widgets::ToastTone::Warn)
                    .timeout(4000.0),
            );
        }
        lead(ui);
        let mut shown = ctx.prefs().get(HIDDEN_KEY).as_deref() != Some("1");
        if switch(
            ui,
            &mut shown,
            "Show the Lucid mascot",
            "Off after a right-click on him, in every role. Turn it back on here.",
        ) {
            keep(ctx, HIDDEN_KEY, if shown { "0" } else { "1" });
        }
        group(ui, "On the prompt bar");
        let was = kept(ctx, PRESENCE_KEY, &PRESENCES);
        let mut presence = was;
        for (id, label, desc) in PRESENCES {
            radio(ui, &mut presence, id, label, desc);
        }
        if presence != was {
            keep(ctx, PRESENCE_KEY, presence);
        }
        group(ui, "Size");
        let was = kept(ctx, SIZE_KEY, &SIZES);
        let mut size = was;
        for (id, label, desc) in SIZES {
            radio(ui, &mut size, id, label, desc);
        }
        if size != was {
            keep(ctx, SIZE_KEY, size);
        }
        note(
            ui,
            "Most of the time he rests in the right corner of the prompt bar, practicing or meditating, and types while a session works. About every five minutes he walks across. Double-click him to send him off, right-click to turn him off. He never covers the prompt, and he holds still when your system asks for reduced motion.",
        );
        let load = self.prefs.poll(ctx);
        if let Some(v) = ready(ui, load) {
            let on = self
                .suggest
                .get_or_insert_with(|| ui_pref(v, SUGGEST_KEY) != Some("0"));
            if switch(
                ui,
                on,
                "Lucid may suggest things",
                "a holiday theme while one is live, and what is new after an update. At most one suggestion each time you open the app, and never while a session is working.",
            ) {
                // setSuggestEnabled: on removes the key, off stores "0".
                let value = if *on { Value::Null } else { json!("0") };
                let body = json!({ "key": SUGGEST_KEY, "value": value }).to_string();
                self.save.send(ctx, EngineCall::post("/api/ui/prefs", body));
            }
        }
        let mut picture = picture_enabled(ctx.prefs());
        if switch(
            ui,
            &mut picture,
            "Lucid may look at a picture of the screen",
            "sent with a question in Ask Lucid when the model can read pictures, so he can see layout, colors and charts. Anything you typed and his own panel are painted over first, and no picture is sent when the screen shows something shaped like a key.",
        ) {
            // setPictureEnabled: on removes the key, off stores "0".
            let kept = if picture {
                ctx.prefs().remove(PICTURE_KEY)
            } else {
                ctx.prefs().set(PICTURE_KEY, "0")
            };
            if let Err(why) = kept {
                ctx.toast(
                    lucid_ui_kit::widgets::ToastOpts::new(
                        "Could not save the picture setting",
                        why.to_string(),
                    )
                    .tone(lucid_ui_kit::widgets::ToastTone::Warn)
                    .timeout(4000.0),
                );
            }
        }
    }
}
