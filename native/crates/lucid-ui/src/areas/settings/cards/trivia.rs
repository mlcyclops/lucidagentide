// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Trivia Wire" card (`secTrivia` and `reseedTrivia` in `desktop/renderer/app.ts`). The on
//! switch (default off), the re-seed sources and each role's generated pack are kept in the UI
//! preferences under the original's keys. The role comes from
//! `/api/settings` (`state.userRole`, "developer" when none). The model stands in for
//! `state.model`: the session model option's `currentValue` from `/api/config`, else the sticky
//! pick from `/api/model/chosen`, else `/api/model/last`, as the renderer's boot default does.
//! The tooltip names the model as `modelLabel` does: its option name from `/api/config`, cleaned,
//! else the id without an `anthropic/` prefix.

use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};

use egui::{Role, Sense, Ui, WidgetInfo, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, check, info_dot, note_rich, note_with};
use lucid_ui_kit::parts::{Button, NoteTone};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, s};
use super::super::form::{lead, note};
use super::notifications::switch;
use super::{Card, CardReq, keep};
use crate::areas::{AreaCtx, EngineCall};

/// `TRIVIA_MIN_PACK`: below this the current pack is kept.
const MIN_PACK: usize = 8;

const ON_KEY: &str = "lucid.trivia-enabled";
const SOURCES_KEY: &str = "lucid.trivia-sources";
/// The source names, in the order of [`Trivia::sources`].
const SOURCES: [&str; 3] = ["sessions", "kg", "codegraph"];

/// `TRIVIA_PACK_PREFIX`: a role's generated pack, `{questions, at, model}`.
fn pack_key(role: &str) -> String {
    format!("lucid.trivia-pack.{role}")
}

/// `storedTriviaPack`: the kept questions that pass [`is_question`], if there are enough.
fn stored_pack(ctx: &AreaCtx<'_>, role: &str) -> Option<Vec<Value>> {
    let raw = ctx.prefs().get(&pack_key(role))?;
    let kept: Value = serde_json::from_str(&raw).ok()?;
    let mut questions = arr(&kept, "questions").to_vec();
    questions.retain(is_question);
    (questions.len() >= MIN_PACK).then_some(questions)
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Trivia {
        settings: Fetch::new("/api/settings"),
        chosen: Fetch::new("/api/model/chosen"),
        last: Fetch::new("/api/model/last"),
        config: Fetch::new("/api/config"),
        reseed: Call::default(),
        role: String::new(),
        model: String::new(),
        on: false,
        sources: [false; 3],
        pack: None,
    })
}

#[derive(Debug)]
struct Trivia {
    settings: Fetch,
    chosen: Fetch,
    last: Fetch,
    config: Fetch,
    reseed: Call,
    /// The role and model the in-flight re-seed asked for.
    role: String,
    model: String,
    /// `triviaEnabled` (default off), as last read.
    on: bool,
    /// `triviaSources` (all off), as last read: see [`SOURCES`].
    sources: [bool; 3],
    /// The pack shown and its role. The ticker that plays it is not ported.
    pack: Option<(Vec<Value>, String)>,
}

/// `isTriviaQuestion`: topic, q, four choices, answer 0-3 and an explanation, all non-blank.
fn is_question(v: &Value) -> bool {
    let filled = |k: &str| !s(v, k).trim().is_empty();
    let choices = arr(v, "c");
    filled("topic")
        && filled("q")
        && filled("x")
        && choices.len() == 4
        && choices
            .iter()
            .all(|c| c.as_str().is_some_and(|c| !c.trim().is_empty()))
        && v.get("a").and_then(Value::as_u64).is_some_and(|a| a <= 3)
}

/// Whether `s` ends with `suffix`, ASCII case-insensitively.
fn ends_ci(s: &str, suffix: &str) -> bool {
    s.len() >= suffix.len()
        && s.is_char_boundary(s.len() - suffix.len())
        && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

/// `cleanModelName` (`desktop/renderer/app.ts:429`): drops a trailing `· AskSage Gov`,
/// `· AskSage` or `· Gov` (any case, any spacing) and trims; a name that strips to nothing stays
/// as it was.
fn clean_model_name(name: &str) -> String {
    let t = name.trim_end();
    let mut rests = Vec::new();
    if ends_ci(t, "gov") {
        let r = &t[..t.len() - 3];
        rests.push(r);
        let r2 = r.trim_end();
        if r2.len() < r.len() && ends_ci(r2, "asksage") {
            rests.push(&r2[..r2.len() - 7]);
        }
    }
    if ends_ci(t, "asksage") {
        rests.push(&t[..t.len() - 7]);
    }
    let out = rests
        .into_iter()
        .find_map(|r| r.trim_end().strip_suffix('·'))
        .unwrap_or(name)
        .trim();
    if out.is_empty() { name } else { out }.to_owned()
}

/// `modelLabel` (`desktop/renderer/app.ts:474`): the model option's cleaned name from the
/// config, else `prettyModel` (the id without an `anthropic/` prefix).
fn model_label(config: &Load, value: &str) -> String {
    let opts = match config {
        Load::Ready(v) => v.get("data").and_then(Value::as_array).map(Vec::as_slice),
        _ => None,
    };
    opts.unwrap_or_default()
        .iter()
        .find(|c| s(c, "id") == "model")
        .and_then(|c| arr(c, "options").iter().find(|o| s(o, "value") == value))
        .map_or_else(
            || value.strip_prefix("anthropic/").unwrap_or(value).to_owned(),
            |o| clean_model_name(s(o, "name")),
        )
}

/// The session's model option `currentValue` in a `/api/config` reply, if loaded.
fn active_model(config: &Load) -> &str {
    let Load::Ready(v) = config else { return "" };
    v.get("data")
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|c| s(c, "id") == "model"))
        .map_or("", |c| s(c, "currentValue"))
}

/// A string reply's `data`, if loaded.
fn data_str(load: &Load) -> &str {
    match load {
        Load::Ready(v) => v.get("data").and_then(Value::as_str).unwrap_or(""),
        _ => "",
    }
}

impl Trivia {
    /// Lands a re-seed reply: adopt a valid pack, else keep the current one (fail-quiet).
    fn landed(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        let res = r.ok().and_then(|v| v.get("data").cloned());
        let res = res.as_ref();
        let ok = res.is_some_and(|d| d.get("ok").and_then(Value::as_bool) == Some(true));
        let questions: Vec<Value> = res
            .filter(|_| ok)
            .map(|d| arr(d, "questions"))
            .unwrap_or_default()
            .iter()
            .filter(|q| is_question(q))
            .cloned()
            .collect();
        let n = questions.len();
        let role = std::mem::take(&mut self.role);
        if n >= MIN_PACK {
            let used: Vec<&str> = res
                .map(|d| arr(d, "usedSources"))
                .unwrap_or_default()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let from = if used.is_empty() {
                String::new()
            } else {
                format!(" from {}", used.join(", "))
            };
            ctx.toast(
                ToastOpts::new(
                    "Fresh trivia ready",
                    format!("{n} questions generated for your {role} role{from}."),
                )
                .timeout(3600.0),
            );
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            let at = now.map_or(0, |t| t.as_millis());
            let kept = json!({ "questions": questions, "at": at, "model": self.model });
            keep(ctx, &pack_key(&role), &kept.to_string());
            self.pack = Some((questions, role));
            return;
        }
        let blocked = res.is_some_and(|d| d.get("blocked").and_then(Value::as_bool) == Some(true));
        let opts = if blocked {
            ToastOpts::new(
                "Re-seed blocked",
                "The source content didn't pass the security scan, so nothing was generated - your current pack is unchanged.",
            )
            .tone(ToastTone::Warn)
        } else {
            let reason = res.map_or("", |d| s(d, "reason"));
            let reason = if reason.is_empty() {
                "The model didn't return enough usable questions"
            } else {
                reason
            };
            ToastOpts::new(
                "Kept the current pack",
                format!("{reason} - keeping your current pack."),
            )
            .tone(ToastTone::Info)
        };
        ctx.toast(opts.timeout(4200.0));
    }

    /// The re-seed's sources, kept when one is flipped.
    fn sources_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        sources_label(ui);
        let rows: [(&str, &str); 3] = [
            (
                "Past sessions & chats",
                "Recent work: reads the titles of your recent chats in this workspace to pick topics. On-device, scanned before use.",
            ),
            (
                "Knowledge Graph",
                "Your knowledge graph: reads your saved interests & skills. Only used when your Knowledge Graph is unlocked - otherwise it contributes nothing.",
            ),
            (
                "Code graph",
                "Workspace code: reads file/symbol names from the code graph to infer your stack. Only used once the code graph has been built.",
            ),
        ];
        let mut flipped = false;
        for (on, (label, tip)) in self.sources.iter_mut().zip(rows) {
            flipped |= tooltip(check(ui, on, label, label), tip).changed();
        }
        if flipped {
            let [sessions, kg, codegraph] = self.sources;
            let kept = json!({ "sessions": sessions, "kg": kg, "codegraph": codegraph });
            keep(ctx, SOURCES_KEY, &kept.to_string());
        }
    }

    /// The pack status line and its "Use built-in" reset.
    fn pack_status(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, role: &str) {
        if self.pack.as_ref().is_none_or(|(_, r)| r != role) {
            self.pack = stored_pack(ctx, role).map(|q| (q, role.to_owned()));
        }
        match &self.pack {
            Some((q, r)) if r == role => {
                let n = q.len();
                let text = format!("Using a generated {role} pack ({n} questions).");
                let spans = [Span::T(text.as_str())];
                let back = note_with(ui, NoteTone::Ok, "check", &spans, |ui| {
                    ui.add(Button::new("Use built-in").icon("restore").icon_size(11.0))
                });
                if back.inner.clicked() {
                    self.pack = None;
                    if let Err(why) = ctx.prefs().remove(&pack_key(role)) {
                        ctx.toast(
                            ToastOpts::new("Could not save the setting", why.to_string())
                                .tone(ToastTone::Warn),
                        );
                    }
                    ctx.toast(
                        ToastOpts::new(
                            "Back to the built-in pack",
                            "The generated questions were cleared for this role. Arcade and trivia points and trivia accuracy are unchanged.",
                        )
                        .timeout(2600.0),
                    );
                }
            }
            _ => {
                let text = format!(
                    "Using the built-in {role} pack. Check a source and Recycle to tailor it to your work."
                );
                note_rich(ui, NoteTone::Plain, "info", &[Span::T(&text)]);
            }
        }
    }
}

/// `.triv-lbl` with its explanation.
fn sources_label(ui: &mut Ui) {
    const TEXT: &str = "Personalize from your context";
    const TIP: &str = "Personalize the questions|Pick which of your own on-device context the model may read to choose topics. Each source is scanned before the model sees it; the run is tool-free.";
    let l = look(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let style = CAPTION.weight(600.0).spacing(0.44).upper();
        let room = ui.available_width() - 24.0;
        let g = style.one_line(ui.ctx(), TEXT, l.txt_3, room);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x, 18.0), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, TEXT));
        let at = egui::pos2(rect.left(), rect.center().y - g.size().y / 2.0);
        ui.painter().galley(at, g, l.txt_3);
        info_dot(ui, TIP);
    });
}

impl Card for Trivia {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.reseed.poll() {
            self.landed(ctx, r);
        }
    }

    fn reopen(&mut self) -> bool {
        self.settings = Fetch::new("/api/settings");
        self.chosen = Fetch::new("/api/model/chosen");
        self.last = Fetch::new("/api/model/last");
        self.config = Fetch::new("/api/config");
        true
    }

    fn sub(&self) -> Option<Cow<'static, str>> {
        // `secTrivia`: " · on-device" joins the header once the game is on.
        self.on
            .then_some(Cow::Borrowed("status-bar game \u{b7} on-device"))
    }
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.background(ctx);
        self.on = ctx.prefs().get(ON_KEY).as_deref() == Some("1");
        let kept: Value = ctx
            .prefs()
            .get(SOURCES_KEY)
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        self.sources = SOURCES.map(|name| kept[name] == true);
        lead(ui);
        if switch(
            ui,
            &mut self.on,
            "Show the Trivia Wire",
            "a word-game ticker that scrolls in the status bar while the agent works, or when you're idle with work to return to. Answer with a click or the A-D keys.",
        ) {
            keep(ctx, ON_KEY, if self.on { "1" } else { "0" });
            let (title, desc) = if self.on {
                (
                    "Trivia Wire on",
                    "It'll scroll in the status bar while the agent works or you're idle.",
                )
            } else {
                (
                    "Trivia Wire off",
                    "Hidden everywhere - switch it back on here anytime.",
                )
            };
            ctx.toast(ToastOpts::new(title, desc).timeout(2600.0));
        }
        if !self.on {
            note(
                ui,
                "Off - the ticker stays hidden until you switch it back on here. Arcade scoring and your shared LUCID points remain active.",
            );
            return;
        }
        // The role only names the pack; a failed read keeps the original's "developer" fallback.
        let role = match self.settings.poll(ctx) {
            Load::Ready(v) => v.get("data").map_or("", |d| s(d, "role")),
            _ => "",
        };
        let role = if role.is_empty() { "developer" } else { role }.to_owned();
        // `state.model`: the session's model option as it is now (`currentValue` in
        // `/api/config`), so the sources go to the provider in use. Before the config is in,
        // the sticky pick, else the last model, as the renderer's boot default does.
        let mut model = active_model(self.config.poll(ctx)).to_owned();
        if model.is_empty() {
            data_str(self.chosen.poll(ctx)).clone_into(&mut model);
        }
        if model.is_empty() {
            data_str(self.last.poll(ctx)).clone_into(&mut model);
        }

        self.sources_ui(ui, ctx);
        let busy = self.reseed.busy();
        let label = if busy {
            "Generating…"
        } else {
            "Recycle trivia"
        };
        let shown = if model.is_empty() {
            "your model".to_owned()
        } else {
            model_label(self.config.poll(ctx), &model)
        };
        let r = ui.add_enabled(
            !model.is_empty() && !busy,
            Button::new(label).icon("refresh"),
        );
        let r = tooltip(
            r,
            &format!(
                "Recycle the trivia: generates a fresh {role} pack with {shown} from the sources you've checked. Runs on your model, scanned and tool-free. Falls back to the built-in pack if it can't."
            ),
        );
        if r.clicked() {
            let [sessions, kg, codegraph] = self.sources;
            let body = json!({
                "model": model,
                "role": role,
                "sources": { "sessions": sessions, "kg": kg, "codegraph": codegraph },
            });
            self.role.clone_from(&role);
            self.reseed.send(
                ctx,
                EngineCall::post("/api/trivia/reseed", body.to_string()),
            );
        }
        self.pack_status(ui, ctx, &role);
        note(
            ui,
            "LUCID points combine arcade and trivia earnings and are saved on this device. Recycling questions or switching packs keeps your points and trivia accuracy.",
        );
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    /// Golden pairs from `native/fixtures/lucid-ui/settings/appear2/gen.ts`.
    #[test]
    fn model_label_matches_the_typescript() {
        let g: Value = serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/settings/appear2/model-label.json"
        ))
        .expect("golden json");
        let pairs = |k: &str| -> Vec<(String, String)> {
            serde_json::from_value(g[k].clone()).expect("pairs")
        };
        for (name, want) in pairs("clean") {
            assert_eq!(super::clean_model_name(&name), want, "{name:?}");
        }
        for (value, want) in pairs("pretty") {
            assert_eq!(
                super::model_label(&super::Load::Idle, &value),
                want,
                "{value:?}"
            );
        }
        // `/api/config` (`desktop/dev.ts:6420`): the option's name wins, cleaned.
        let config: Value = serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/settings/appear2/config.json"
        ))
        .expect("config json");
        let config = super::Load::Ready(config);
        assert_eq!(super::model_label(&config, "asksage-openai/gpt-6"), "GPT-6");
        assert_eq!(super::model_label(&config, "anthropic/other"), "other");
    }
}
