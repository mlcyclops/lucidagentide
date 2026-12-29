// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Voice" card (`secVoice`, `whisperCardHtml`, `hydrateVoiceEndpoints`, `loadVoices` and
//! their handlers in `desktop/renderer/app.ts`, P-VOICE.1 to P-VOICE.8, P-STT.2b and P-STT.6): the `ElevenLabs` key,
//! the STT and TTS engines, the managed Local Whisper block, imported dots.tts endpoints, the voice
//! picker and the read-aloud flags. Every setting is the engine's (`/api/voice-settings`); the card
//! adopts each reply, so what it shows is what the engine stored.

use crate::areas::settings::form::clicked_once;
use egui::{Align, Layout, Role, Sense, Ui, WidgetInfo, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::hairline;
use lucid_ui_kit::parts::form::{self, Span, group_label, note_rich};
use lucid_ui_kit::parts::{
    Button, ButtonKind, IconButton, IconButtonKind, NoteTone, TextInput, Tone, badge, badge_icon,
    keyed,
};
use lucid_ui_kit::type_scale::{CAPTION, NOTE, ROW, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Map, Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, not_done, refusal, s};
use super::super::form::{
    bare_row, check_row, field_width, icon_btn, marks, note, note_icon, prov, prov_head, prov_hint,
    said_as, trail_width, voice_row,
};
use super::embeddings::Secret;
use super::{Card, CardReq};
use crate::areas::chat::voice::{VoiceFlagsSet, VoiceSettingsSaved};
use crate::areas::providers::hub_ui::KEY_NOT_CLEARED;
use crate::areas::{AreaCtx, EngineCall, ShellEvent};

/// `KEY_NOT_SAVED` in app.ts.
const KEY_NOT_SAVED: &str = "The OS vault could not store it, so nothing was saved. Check that you are signed in to this account's keychain, then try again.";
const EL_SIGNUP: &str = "https://try.elevenlabs.io/nru4d3mgw8b5";
const EL_KEYS: &str = "https://elevenlabs.io/app/settings/api-keys";

/// `#voiceStt` options.
const STT: [(&str, &str); 3] = [
    ("whisper", "Offline Whisper - air-gap / DoD"),
    ("whistle", "Whistle (in-process)"),
    ("elevenlabs", "ElevenLabs Scribe - cloud"),
];
/// `#voiceTts` options.
const TTS: [(&str, &str); 4] = [
    ("elevenlabs", "ElevenLabs - cloud, custom voices"),
    ("openai-tts", "ChatGPT / OpenAI - cloud"),
    ("local-tts", "Kokoro - offline, air-gap"),
    ("dots-tts", "dots.tts - self-hosted DGX, your cloned voices"),
];

/// The read-aloud flags (`desktop/voice_flags.ts` `ReadAloudFlags`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Flags {
    auto: bool,
    conv: bool,
    digest: bool,
}

/// One change to the flags; `None` leaves a flag alone.
#[derive(Debug, Clone, Copy, Default)]
struct FlagPatch {
    auto: Option<bool>,
    conv: Option<bool>,
    digest: Option<bool>,
}

/// `applyReadAloudPatch`: auto-speak off wins and clears conversation; conversation on brings
/// auto-speak with it; digest is a preference that survives auto-speak off.
fn apply_read_aloud(cur: Flags, p: FlagPatch) -> Flags {
    let mut n = Flags {
        auto: p.auto.unwrap_or(cur.auto),
        conv: p.conv.unwrap_or(cur.conv),
        digest: p.digest.unwrap_or(cur.digest),
    };
    if p.auto == Some(false) {
        n.conv = false;
    } else if p.conv == Some(true) {
        n.auto = true;
    }
    if !n.auto {
        n.conv = false;
    }
    n
}

/// The engine's voice settings as the card shows them.
#[derive(Debug, Default)]
struct Vs {
    stt: String,
    tts: String,
    flags: Flags,
}

impl Vs {
    fn from(v: &Value) -> Self {
        Self {
            stt: Some(s(v, "sttProvider"))
                .filter(|x| !x.is_empty())
                .unwrap_or("whisper")
                .to_owned(),
            tts: Some(s(v, "ttsProvider"))
                .filter(|x| !x.is_empty())
                .unwrap_or("elevenlabs")
                .to_owned(),
            flags: Flags {
                auto: b(v, "ttsAutoSpeak"),
                conv: b(v, "ttsConversation"),
                digest: b(v, "ttsDigest"),
            },
        }
    }
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Voice {
        auth: Fetch::new("/api/auth"),
        vset: Fetch::new("/api/voice-settings"),
        voices: Fetch::new("/api/voices"),
        whisper: Fetch::new("/api/whisper/status"),
        endpoints: Fetch::new("/api/voice/endpoints"),
        reseed: true,
        ..Voice::default()
    })
}

#[derive(Debug, Default)]
struct Voice {
    auth: Fetch,
    vset: Fetch,
    voices: Fetch,
    whisper: Fetch,
    endpoints: Fetch,
    /// Seeded from the first settings reply, then from every patch reply.
    st: Option<Vs>,
    stt_url: String,
    dots_url: String,
    /// The voice the picker shows; reseeded from `/api/voices` `selected` when it lands.
    chosen: String,
    reseed: bool,
    el_key: Secret,
    /// The URL values last adopted from the engine (a field differing from them is being edited).
    saved_urls: (String, String),
    key: Call,
    /// The env the key call is for, and whether it was a save (not a clear).
    key_env: (String, bool),
    patch: Call,
    /// The patch in flight touched a read-aloud flag / the TTS engine.
    patch_kind: (bool, bool),
    fav: Call,
    /// The favorite toggle in flight adds (not removes).
    fav_add: Option<bool>,
    whisper_tier: Option<String>,
    wstart: Call,
    wstop: Call,
    wremove: Call,
    wremove_tier: String,
    last_wpoll: f64,
    activate: Call,
    /// An exported endpoint file's text, pasted (the original opens a file dialog).
    import_json: String,
    import: Call,
    /// A TTS engine switch is in flight; the list on screen is still the old engine's.
    engine_changing: bool,
}

fn data(l: &Load) -> Option<&Value> {
    match l {
        Load::Ready(v) => v.get("data").filter(|d| !d.is_null()),
        _ => None,
    }
}

/// `{ ok, data }` reply's `data`, or `None` for a failure.
fn reply_data(r: Result<Value, String>) -> Option<Value> {
    r.ok()
        .and_then(|v| v.get("data").cloned())
        .filter(|d| !d.is_null())
}

/// The picker's offered tiers; an unrunnable one is greyed with its reason.
fn tier_opts(tiers: &[Value]) -> Vec<(String, String, bool, String)> {
    tiers
        .iter()
        .filter(|t| b(t, "offered"))
        .map(|t| {
            let mut label = s(t, "label").to_owned();
            if b(t, "installed") {
                label.push_str(" \u{b7} installed");
            }
            if !b(t, "runnable") {
                label.push_str(" \u{b7} ");
                label.push_str(s(t, "reason"));
            }
            (
                s(t, "tier").to_owned(),
                label,
                b(t, "runnable"),
                s(t, "reason").to_owned(),
            )
        })
        .collect()
}

/// A select in a [`voice_row`] that fills it; `opts` are `(value, label, enabled, why disabled)`.
fn select_row(
    ui: &mut Ui,
    label: &str,
    name: &str,
    cur: &str,
    opts: &[(String, String, bool, String)],
) -> Option<String> {
    voice_row(ui, label, |ui, _| {
        let w = ui.available_width();
        select(ui, name, w, cur, opts)
    })
}

fn select(
    ui: &mut Ui,
    name: &str,
    w: f32,
    cur: &str,
    opts: &[(String, String, bool, String)],
) -> Option<String> {
    let shown = opts
        .iter()
        .find(|o| o.0 == cur)
        .map_or(cur, |o| o.1.as_str());
    let mut picked = None;
    let r = form::select(ui, name, w, shown, |ui| {
        for (v, label, en, why) in opts {
            let r = ui.add_enabled(*en, egui::Button::selectable(v == cur, label.as_str()));
            if !why.is_empty() {
                r.clone().on_disabled_hover_text(why.as_str());
            }
            if r.clicked() && v != cur {
                picked = Some(v.clone());
            }
        }
    });
    ui.ctx()
        .accesskit_node_builder(r.response.id, |n| n.set_label(name));
    picked
}

impl Voice {
    fn send_patch(&mut self, ctx: &AreaCtx<'_>, patch: Value) {
        self.patch_kind.0 = ["ttsAutoSpeak", "ttsConversation", "ttsDigest"]
            .iter()
            .any(|k| patch.get(k).is_some());
        self.patch_kind.1 = patch.get("ttsProvider").is_some() || patch.get("ttsVoice").is_some();
        self.engine_changing |= patch.get("ttsProvider").is_some();
        let mut body = patch;
        if self.patch_kind.0 {
            body["ttsReadAloudChosen"] = json!(true);
        }
        self.patch.send(
            ctx,
            EngineCall::post("/api/voice-settings", body.to_string()),
        );
    }

    fn adopt(&mut self, d: &Value) {
        self.st = Some(Vs::from(d));
        // A field the user is typing in (it differs from the last adopted value) is kept.
        if self.stt_url == self.saved_urls.0 {
            s(d, "sttUrl").clone_into(&mut self.stt_url);
        }
        if self.dots_url == self.saved_urls.1 {
            s(d, "dotsTtsUrl").clone_into(&mut self.dots_url);
        }
        self.saved_urls = (s(d, "sttUrl").to_owned(), s(d, "dotsTtsUrl").to_owned());
    }

    /// Drops the list of the engine that was: nothing of it may stay selected or favorited.
    fn new_engine_voices(&mut self) {
        self.voices = Fetch::new("/api/voices");
        self.chosen.clear();
        self.reseed = true;
    }

    fn reload_voices(&mut self, ctx: &AreaCtx<'_>) {
        self.reseed = true;
        self.voices.reload(ctx);
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.patch.poll() {
            if std::mem::take(&mut self.engine_changing) {
                self.new_engine_voices();
            }
            match reply_data(r) {
                Some(d) => {
                    self.adopt(&d);
                    ctx.raise(ShellEvent::of(VoiceSettingsSaved));
                    if self.patch_kind.1 {
                        self.reload_voices(ctx);
                    }
                }
                None if self.patch_kind.0 => ctx.toast(
                    ToastOpts::new(
                        "Couldn't save the voice setting",
                        "It applies now, but the engine didn't answer, so it may not survive a restart.",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4500.0),
                ),
                None => {
                    // The picker goes back to the voice the engine has.
                    self.reload_voices(ctx);
                    not_done(
                        ctx,
                        "Voice setting not saved",
                        "The engine did not take it; the previous setting stands.".to_owned(),
                    );
                }
            }
        }
        if let Some(r) = self.key.poll() {
            let (env, saving) = std::mem::take(&mut self.key_env);
            let ok = r.as_ref().is_ok_and(|v| b(v, "ok"));
            if !saving && !ok {
                not_done(
                    ctx,
                    &format!("{env} not removed"),
                    KEY_NOT_CLEARED.to_owned(),
                );
                self.auth.reload(ctx);
            } else if !ok {
                ctx.toast(
                    ToastOpts::new(format!("{env} not saved"), KEY_NOT_SAVED)
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                );
            } else {
                if saving {
                    self.el_key.0.clear();
                    ctx.toast(
                        ToastOpts::new(
                            format!("{env} saved"),
                            "Stored on this machine and passed to omp. New turns use it.",
                        )
                        .timeout(2800.0),
                    );
                }
                self.auth.reload(ctx);
                self.reload_voices(ctx);
            }
        }
        if let Some(r) = self.fav.poll() {
            self.reload_voices(ctx);
            let added = self.fav_add.take().unwrap_or(false);
            if let Some(why) = refusal(&r) {
                not_done(ctx, "Favorites not changed", why);
                return;
            }
            let (t, d) = if added {
                (
                    "Added to favorites",
                    "This voice now appears first in the picker.",
                )
            } else {
                ("Removed from favorites", "Removed from your favorites.")
            };
            ctx.toast(ToastOpts::new(t, d).timeout(1800.0));
        }
        self.land_whisper(ctx);
        self.land_activate(ctx);
    }

    fn land_whisper(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.wstart.poll() {
            let d = reply_data(r).unwrap_or(Value::Null);
            if b(&d, "ok") {
                ctx.toast(
                    ToastOpts::new(
                        "Local Whisper is running",
                        "Offline speech-to-text is live; click the mic to dictate.",
                    )
                    .tone(ToastTone::Ok)
                    .timeout(4000.0),
                );
            } else {
                let why = Some(s(&d, "reason"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or("See Settings \u{2192} Voice.");
                ctx.toast(
                    ToastOpts::new("Couldn't start local Whisper", why)
                        .tone(ToastTone::Warn)
                        .timeout(5000.0),
                );
            }
            self.whisper.reload(ctx);
        }
        if self.wstop.poll().is_some() {
            self.whisper.reload(ctx);
        }
        if let Some(r) = self.wremove.poll() {
            let d = reply_data(r).unwrap_or(Value::Null);
            if b(&d, "ok") {
                let desc = format!("The {} weights were deleted from disk.", self.wremove_tier);
                ctx.toast(
                    ToastOpts::new("Model removed", desc)
                        .tone(ToastTone::Ok)
                        .timeout(3000.0),
                );
            } else {
                let why = Some(s(&d, "reason"))
                    .filter(|x| !x.is_empty())
                    .unwrap_or("See Settings \u{2192} Voice.");
                ctx.toast(
                    ToastOpts::new("Couldn't remove the model", why)
                        .tone(ToastTone::Warn)
                        .timeout(4500.0),
                );
            }
            self.whisper.reload(ctx);
        }
    }

    fn land_activate(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.import.poll() {
            let imported = r.as_ref().is_ok_and(|v| {
                b(v, "ok") && v.get("data").is_some_and(|d| !s(d, "imported").is_empty())
            });
            if imported {
                self.import_json.clear();
                self.endpoints.reload(ctx);
                ctx.toast(
                    ToastOpts::new(
                        "Endpoint imported",
                        "Pick it in the Endpoints list to activate it.",
                    )
                    .timeout(3600.0),
                );
            } else {
                ctx.toast(
                    ToastOpts::new(
                        "Import rejected",
                        "Not a valid lucid-voice-endpoint file (wrong shape, or it carries a credential-like field - secrets never travel in endpoint exports).",
                    )
                    .tone(ToastTone::Danger),
                );
            }
        }
        if let Some(r) = self.activate.poll() {
            match reply_data(r) {
                None => ctx.toast(
                    ToastOpts::new(
                        "Couldn't activate",
                        "The engine didn't answer - is it running?",
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4000.0),
                ),
                Some(d) => {
                    let url = s(&d, "url").to_owned();
                    // Activation makes dots.tts the engine at this url (`activateVoiceEndpoint`).
                    if !url.is_empty() {
                        url.clone_into(&mut self.dots_url);
                        url.clone_into(&mut self.saved_urls.1);
                    }
                    if let Some(st) = &mut self.st {
                        "dots-tts".clone_into(&mut st.tts);
                    }
                    ctx.raise(ShellEvent::of(VoiceSettingsSaved));
                    self.endpoints.reload(ctx);
                    self.new_engine_voices();
                    let at = if url.is_empty() {
                        "the imported endpoint".to_owned()
                    } else {
                        url
                    };
                    ctx.toast(
                        ToastOpts::new(
                            "Endpoint activated",
                            format!("dots.tts now speaks through {at}. Pick a voice below."),
                        )
                        .timeout(3600.0),
                    );
                }
            }
        }
    }

    fn el_key_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        const SAVE: &[(&str, &str)] = &[("check", "Save")];
        const BOTH: &[(&str, &str)] = &[("check", "Save"), ("", "Clear")];
        /// `PROV_HINTS.elevenlabs`; its two links follow.
        const HINT: &str = "Cloud voice (paid) for read-aloud, the podcast, and speech-to-text. Billed per character: a brief/AAR narration (~2-3k chars) runs **~$0.10-$0.30**; one reply is a few cents. Audio leaves the device, so for air-gap/DoD use offline Whisper / Kokoro below.";
        let Some(p) = data(self.auth.poll(ctx))
            .map(|d| arr(d, "others"))
            .and_then(|o| o.iter().find(|p| s(p, "id") == "elevenlabs"))
            .cloned()
        else {
            return;
        };
        let env = s(&p, "env").to_owned();
        let set = b(&p, "keySet");
        let last4 = s(&p, "keyLast4");
        let hint = if set {
            format!("saved \u{2022}\u{2022}{last4} - type to replace")
        } else {
            format!("Paste {env}\u{2026}")
        };
        let busy = self.key.busy();
        let (save, clear) = prov(ui, |ui| {
            prov_head(ui, None, s(&p, "name"), &[], |ui| {
                if set {
                    badge(ui, &format!("key \u{2022}\u{2022}{last4}"), Tone::Cyan);
                } else {
                    badge(ui, "not set", Tone::Neutral);
                }
            });
            let w = field_width(ui, trail_width(ui, &[if set { BOTH } else { SAVE }]));
            let field = TextInput::new(&mut self.el_key.0, &env)
                .hint(&hint)
                .secret();
            let (_, pressed) = bare_row(
                ui,
                w,
                |ui| ui.add(field.width(w)),
                |ui| {
                    if busy {
                        ui.disable();
                    }
                    let save = icon_btn(ui, "check", "Save", ButtonKind::Ok).clicked();
                    (save, set && ui.add(Button::new("Clear")).clicked())
                },
            );
            let links = [("Create an account", EL_SIGNUP), ("API keys", EL_KEYS)];
            if let Some(url) = prov_hint(ui, &marks(HINT), &links) {
                ctx.open_external(url).ok();
            }
            pressed
        });
        if save {
            let val = self.el_key.0.trim().to_owned();
            if val.is_empty() {
                ctx.toast(
                    ToastOpts::new("Nothing to save", "Paste a key first.")
                        .tone(ToastTone::Warn)
                        .timeout(2000.0),
                );
            } else {
                self.key_env = (env.clone(), true);
                self.key.send(
                    ctx,
                    EngineCall::post(
                        "/api/auth/key",
                        json!({ "env": env, "key": val }).to_string(),
                    ),
                );
            }
        } else if clear {
            self.key_env = (env.clone(), false);
            self.key.send(
                ctx,
                EngineCall::post(
                    "/api/auth/key",
                    json!({ "env": env, "key": "" }).to_string(),
                ),
            );
        }
    }

    /// `.voice-whisper-inner`.
    fn whisper_block(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(st) = self.whisper_status(ui, ctx) else {
            return;
        };
        let l = look(ui.ctx());
        soft_rule(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            NOTE.weight(700.0).line_label(ui, "Local Whisper", l.txt_2);
            CAPTION.line_label(ui, "offline STT on this machine", l.txt_3);
        });
        note_rich(ui, NoteTone::Plain, "info", &[Span::T(s(&st, "summary"))]);
        if !b(&st, "binAvailable") {
            note_rich(ui, NoteTone::Plain, "info", &[Span::T(s(&st, "binHint"))]);
        }
        self.whisper_controls(ui, ctx, &st);
        self.installed_models(ui, ctx, &st);
    }

    /// The status, polled every 500 ms while the long start request runs or the engine says an
    /// install is under way (started before Settings was opened again), so the bar shows live
    /// download progress. Best-effort: nothing is drawn until it lands (`card.innerHTML = ""`).
    fn whisper_status(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Option<Value> {
        let now = ui.input(|i| i.time);
        let installing = data(self.whisper.state()).is_some_and(|d| b(&d["install"], "active"));
        if self.wstart.busy() || installing {
            // One read at a time: a slow one still lands.
            if now - self.last_wpoll >= 0.5 && !self.whisper.pending() {
                self.last_wpoll = now;
                self.whisper.reload(ctx);
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(500));
        }
        data(self.whisper.poll(ctx)).cloned()
    }

    fn whisper_controls(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, st: &Value) {
        let now = ui.input(|i| i.time);
        let running = b(st, "running");
        let active = s(st, "activeTier");
        let inst = st.get("install").unwrap_or(&Value::Null);
        if b(inst, "active") {
            let starting = s(inst, "phase") == "starting";
            let f = if starting {
                1.0
            } else {
                inst.get("fraction").and_then(Value::as_f64).unwrap_or(0.0)
            };
            let pct = (f * 100.0).round();
            let label = if starting {
                "Starting the server\u{2026}".to_owned()
            } else {
                format!("Downloading model {pct}%")
            };
            let frac: f32 = format!("{f}").parse().unwrap_or(0.0);
            progress(ui, frac, &label);
        } else if b(st, "capable") {
            let pick = self.whisper_tier.clone().unwrap_or_else(|| {
                [
                    s(st, "activeTier"),
                    s(st, "defaultTier"),
                    s(st, "recommended"),
                ]
                .into_iter()
                .find(|x| !x.is_empty())
                .unwrap_or("")
                .to_owned()
            });
            let opts = tier_opts(arr(st, "tiers"));
            if let Some(t) = select_row(ui, "Model", "Whisper model", &pick, &opts) {
                self.whisper_tier = Some(t);
            }
            let row = vec2(ui.available_width(), 26.0);
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_height(row.y);
                if running {
                    let stop = ui.add_enabled_ui(!self.wstop.busy(), |ui| {
                        clicked_once(&icon_btn(ui, "close", "Stop", ButtonKind::Default))
                    });
                    if stop.inner {
                        self.wstop.send(ctx, EngineCall::post("/api/whisper/stop", "{}"));
                    }
                } else {
                    let busy = self.wstart.busy();
                    let label = if busy { "Working\u{2026}" } else { "Install & start" };
                    let start = ui.add_enabled_ui(b(st, "binAvailable") && !busy, |ui| {
                        clicked_once(&icon_btn(ui, "expand", label, ButtonKind::Ok))
                    });
                    if start.inner {
                        ctx.toast(
                            ToastOpts::new(
                                "Setting up local Whisper\u{2026}",
                                "Downloading the model if needed and starting the offline server; this can take a bit.",
                            )
                            .timeout(4000.0),
                        );
                        let body = if pick.is_empty() { json!({}) } else { json!({ "tier": pick }) };
                        self.last_wpoll = now;
                        self.wstart.send(ctx, EngineCall::post("/api/whisper/start", body.to_string()));
                    }
                }
                // `.whisper-status { margin-left: auto }`.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if running && active.is_empty() {
                        badge_icon(ui, "check", "running", Tone::Green);
                    } else if running {
                        badge_icon(ui, "check", &format!("running \u{b7} {active}"), Tone::Green);
                    } else {
                        badge(ui, "stopped", Tone::Neutral);
                    }
                });
            });
        }
    }

    /// Every downloaded model with its size and Remove (the loaded tier shows "in use").
    fn installed_models(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, st: &Value) {
        let running = b(st, "running");
        let active = s(st, "activeTier");
        let tiers = arr(st, "tiers");
        let installed: Vec<&Value> = tiers.iter().filter(|t| b(t, "installed")).collect();
        if !installed.is_empty() {
            let l = look(ui.ctx());
            CAPTION.line_label(ui, "Installed models", l.txt_3);
            for t in installed {
                let tier = s(t, "tier");
                let mb = t
                    .get("diskMB")
                    .and_then(Value::as_f64)
                    .or_else(|| t.get("approxMB").and_then(Value::as_f64))
                    .unwrap_or(0.0)
                    .round();
                let row = vec2(ui.available_width(), 26.0);
                // A finished download adds a row: a press stays with its model.
                keyed(ui, ("whisper", &tier), |ui| {
                    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if running && active == tier {
                            badge_icon(ui, "check", "in use", Tone::Green);
                        } else {
                            let r = ui.add_enabled_ui(!self.wremove.busy(), |ui| {
                                icon_btn(ui, "close", "Remove", ButtonKind::Danger)
                            });
                            let tip = format!("Delete {mb} MB of model weights from disk");
                            let r = said_as(r.inner, format!("Remove {}", s(t, "label")));
                            if clicked_once(&tooltip(r, &tip)) {
                                tier.clone_into(&mut self.wremove_tier);
                                let body = json!({ "tier": tier }).to_string();
                                self.wremove
                                    .send(ctx, EngineCall::post("/api/whisper/remove", body));
                            }
                        }
                        if !b(t, "offered") {
                            badge(ui, "not offered", Tone::Amber);
                        }
                        badge(ui, &format!("{mb} MB"), Tone::Cyan);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            SMALL.line_label(ui, s(t, "label"), l.txt_2);
                        });
                    });
                });
            }
        }
    }

    fn endpoints_box(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(d) = data(self.endpoints.poll(ctx)).cloned() else {
            return;
        };
        let eps = arr(&d, "endpoints");
        let active = s(&d, "active");
        let none = if eps.is_empty() {
            "none imported yet"
        } else {
            "choose an imported endpoint\u{2026}"
        };
        let mut opts = vec![(String::new(), none.to_owned(), true, String::new())];
        opts.extend(eps.iter().map(|e| {
            (
                s(e, "id").to_owned(),
                format!("{} ({})", s(e, "label"), s(e, "url")),
                true,
                String::new(),
            )
        }));
        let picked = select_row(ui, "Endpoints", "Endpoints", active, &opts);
        if let Some(id) = picked.filter(|id| !id.is_empty()) {
            let body = json!({ "id": id }).to_string();
            self.activate
                .send(ctx, EngineCall::post("/api/voice/endpoints/activate", body));
        }
        note(
            ui,
            "One-click transfer: in the Private AI Platform's Voice tab hit **Send to LUCID** - the config lands in the handoff folder and appears here on the next Settings open. Configs never carry secrets.",
        );
        voice_row(ui, "Import", |ui, _| {
            let w = field_width(ui, trail_width(ui, &[&[("expand", "Import")]]));
            ui.add(TextInput::new(&mut self.import_json, "Endpoint JSON").width(w));
            let on = !self.import.busy() && !self.import_json.trim().is_empty();
            let go = ui.add_enabled_ui(on, |ui| {
                icon_btn(ui, "expand", "Import", ButtonKind::Default)
            });
            let tip = "Import|Paste a .json exported from the Private AI Platform (Export config)";
            if tooltip(go.inner, tip).clicked() {
                let body = json!({ "json": self.import_json }).to_string();
                self.import
                    .send(ctx, EngineCall::post("/api/voice/endpoints/import", body));
            }
        });
        let rejects = arr(&d, "rejects");
        if !rejects.is_empty() {
            let list: Vec<String> = rejects
                .iter()
                .map(|r| format!("{}: {}", s(r, "file"), s(r, "reason")))
                .collect();
            let list = list.join(" \u{b7} ");
            let spans = [Span::B("Skipped:"), Span::T(" "), Span::T(&list)];
            note_rich(ui, NoteTone::Plain, "shield", &spans);
        }
    }

    fn toggle_fav(&mut self, ctx: &AreaCtx<'_>, mut next: Vec<String>) {
        if self.chosen.is_empty() {
            ctx.toast(
                ToastOpts::new("Pick a voice", "Select a voice to favorite.")
                    .tone(ToastTone::Warn)
                    .timeout(2000.0),
            );
            return;
        }
        let add = !next.contains(&self.chosen);
        self.fav_add = Some(add);
        if add {
            next.push(self.chosen.clone());
        } else {
            next.retain(|f| *f != self.chosen);
        }
        self.fav.send(
            ctx,
            EngineCall::post(
                "/api/voice-settings",
                json!({ "ttsVoiceFavorites": next }).to_string(),
            ),
        );
    }

    fn voice_picker(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let vd = data(self.voices.poll(ctx)).cloned();
        let loading = matches!(self.voices.state(), Load::Idle | Load::Loading) && vd.is_none();
        let list = vd.as_ref().map_or(&[][..], |d| arr(d, "voices"));
        if let Some(d) = &vd
            && self.reseed
        {
            s(d, "selected").clone_into(&mut self.chosen);
            self.reseed = false;
        }
        let favs: Vec<String> = vd
            .as_ref()
            .map(|d| {
                arr(d, "favorites")
                    .iter()
                    .filter_map(|f| f.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mut picked = None;
        let mut fav = false;
        voice_row(ui, "Voice", |ui, _| {
            if self.engine_changing {
                ui.disable();
            }
            {
                let name = |v: &Value| {
                    let c = s(v, "category");
                    if c.is_empty() {
                        s(v, "name").to_owned()
                    } else {
                        format!("{} \u{b7} {c}", s(v, "name"))
                    }
                };
                let shown = if loading {
                    "loading voices\u{2026}".to_owned()
                } else if list.is_empty() {
                    "no voices to list".to_owned()
                } else {
                    list.iter()
                        .find(|v| s(v, "voiceId") == self.chosen)
                        .map(name)
                        .unwrap_or_default()
                };
                let w = ui.available_width() - 38.0;
                let r = form::select(ui, "voiceSelect", w, shown, |ui| {
                    let is_fav = |v: &&Value| favs.iter().any(|f| f == s(v, "voiceId"));
                    let (fl, rest): (Vec<&Value>, Vec<&Value>) = list.iter().partition(is_fav);
                    let mut group = |ui: &mut Ui, title: &str, vs: &[&Value]| {
                        group_label(ui, title);
                        for v in vs {
                            let id = s(v, "voiceId");
                            let option = egui::Button::selectable(id == self.chosen, name(v));
                            if ui.add(option).clicked() {
                                picked = Some(id.to_owned());
                            }
                        }
                    };
                    if !fl.is_empty() {
                        group(ui, "Favorites", &fl);
                    }
                    group(ui, "All voices", &rest);
                });
                ui.ctx()
                    .accesskit_node_builder(r.response.id, |n| n.set_label("Voice"));
                let tip = "Favorite|Star the selected voice - favorites are listed first";
                let star = IconButton::new("spark", tip).kind(IconButtonKind::Boxed);
                fav = ui.add(star.glyph_size(12.0)).clicked();
            }
        });
        if !loading && list.is_empty() {
            let note = vd
                .as_ref()
                .map(|d| s(d, "note"))
                .filter(|n| !n.is_empty())
                .unwrap_or("This engine didn't return a voice list - check its key or URL.");
            note_rich(ui, NoteTone::Plain, "info", &[Span::T(note)]);
        }
        if let Some(id) = picked {
            self.chosen.clone_from(&id);
            self.send_patch(ctx, json!({ "ttsVoice": id }));
        }
        if fav {
            self.toggle_fav(ctx, favs);
        }
    }
}

/// The line over the Local Whisper block.
fn soft_rule(ui: &mut Ui) {
    let ink = look(ui.ctx()).line_soft;
    let size = vec2(ui.available_width(), 1.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    hairline(ui.painter(), rect, ink);
}

/// `.whisper-bar` with its words on the right.
fn progress(ui: &mut Ui, share: f32, label: &str) {
    let l = look(ui.ctx());
    let row = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 9.0;
        ROW.line_label(ui, label, l.txt);
        let size = vec2(ui.available_width(), 6.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, label));
        ui.painter().rect_filled(rect, 3.0, l.bg_3);
        let done = rect.with_max_x(rect.left() + rect.width() * share.clamp(0.0, 1.0));
        ui.painter().rect_filled(done, 3.0, l.accent);
    });
}

impl Card for Voice {
    /// A save lands, and tells the conversation, with Settings closed too.
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    /// Kept while a save (a setting, an endpoint, the key) is in flight, so its reply still lands.
    fn reopen(&mut self) -> bool {
        self.el_key.0.clear();
        self.key.busy() || self.patch.busy() || self.activate.busy()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        let load = self.vset.poll(ctx).clone();
        let d = match &load {
            Load::Ready(v) => v.get("data").cloned().unwrap_or(Value::Null),
            // The original draws the card with defaults while the settings read is null; the
            // port shows the shared loading/error lines instead of guessing.
            other => {
                super::super::fetch::ready(ui, other);
                return;
            }
        };
        if self.st.is_none() {
            self.adopt(&d);
        }
        self.el_key_row(ui, ctx);
        note_icon(
            ui,
            "mic",
            "**Speech-to-text** powers the mic button by the composer. **Offline Whisper** keeps audio on-device (air-gap / DoD); **ElevenLabs Scribe** is cloud (higher accuracy, audio leaves the device).",
        );
        let Some(st) = &self.st else { return };
        let (stt, tts, flags) = (st.stt.clone(), st.tts.clone(), st.flags);

        let stt_opts: Vec<_> = STT
            .iter()
            .map(|(v, l)| ((*v).to_owned(), (*l).to_owned(), true, String::new()))
            .collect();
        let mut patch: Option<Value> = None;
        if let Some(v) = select_row(ui, "STT engine", "STT engine", &stt, &stt_opts) {
            patch = Some(json!({ "sttProvider": v }));
        }
        if stt == "whisper" {
            voice_row(ui, "Whisper URL", |ui, _| {
                // Saved on `change` (blur after an edit), like the original input.
                let w = ui.available_width();
                let field = TextInput::new(&mut self.stt_url, "Whisper URL")
                    .hint("http://localhost:9000 (self-hosted whisper.cpp / faster-whisper)");
                let r = ui.add(field.width(w));
                if r.lost_focus() && self.stt_url != self.saved_urls.0 {
                    // Sent once: the field now matches what was sent until the reply lands.
                    self.stt_url.clone_into(&mut self.saved_urls.0);
                    patch.get_or_insert_with(|| json!({ "sttUrl": self.stt_url }));
                }
            });
        }
        if let Some(p) = patch.take() {
            self.on_patch(ctx, p);
        }
        self.whisper_block(ui, ctx);

        // Engines that cannot speak are greyed with the reason; the selected one stays enabled.
        let engines = data(self.voices.state())
            .map(|d| arr(d, "engines").to_vec())
            .unwrap_or_default();
        let tts_opts: Vec<_> = TTS
            .iter()
            .map(|(v, l)| {
                let e = engines.iter().find(|e| s(e, "id") == *v);
                let ready = e.is_none_or(|e| b(e, "ready")) || *v == tts;
                let why = if ready {
                    String::new()
                } else {
                    e.map_or("", |e| s(e, "reason")).to_owned()
                };
                ((*v).to_owned(), (*l).to_owned(), ready, why)
            })
            .collect();
        if let Some(v) = select_row(ui, "TTS engine", "TTS engine", &tts, &tts_opts) {
            patch = Some(json!({ "ttsProvider": v }));
        }
        if tts == "dots-tts" {
            voice_row(ui, "dots.tts URL", |ui, _| {
                let w = ui.available_width();
                let field = TextInput::new(&mut self.dots_url, "dots.tts URL").hint(
                    "http://127.0.0.1:8084 (the tunnel or proxy mouth of your box's dots.tts service)",
                );
                let r = ui.add(field.width(w));
                if r.lost_focus() && self.dots_url != self.saved_urls.1 {
                    self.dots_url.clone_into(&mut self.saved_urls.1);
                    patch.get_or_insert_with(|| json!({ "dotsTtsUrl": self.dots_url }));
                }
            });
            self.endpoints_box(ui, ctx);
        }
        if let Some(p) = patch.take() {
            self.on_patch(ctx, p);
        }
        self.voice_picker(ui, ctx);

        self.read_aloud(ui, ctx, flags);
    }
}

impl Voice {
    /// The auto-speak, conversation and digest rows (`applyVoicePatch` for the flags).
    fn read_aloud(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, flags: Flags) {
        const AUTO: &str =
            "Read every reply aloud as it streams - the composer's voice button toggles this too.";
        const CONV: &str = "Hands-free turn-taking: the mic opens when the reply finishes speaking, and a few seconds of silence sends your turn. Needs auto-speak.";
        const DIGEST: &str = "Speak the first sentence, then a short digest of the reply instead of every word - made for slow self-hosted engines like dots.tts (5-10s a clip over the VPN). The full text stays in the chat. Needs auto-speak.";
        let mut f = flags;
        let mut fp = FlagPatch::default();
        if check_row(ui, "Auto-speak", &mut f.auto, AUTO).changed() {
            fp.auto = Some(f.auto);
        }
        ui.add_enabled_ui(flags.auto, |ui| {
            if check_row(ui, "Conversation", &mut f.conv, CONV).changed() {
                fp.conv = Some(f.conv);
            }
            if check_row(ui, "Spoken digest", &mut f.digest, DIGEST).changed() {
                fp.digest = Some(f.digest);
            }
        });
        if fp.auto.is_some() || fp.conv.is_some() || fp.digest.is_some() {
            // Applied now, like `applyVoicePatch`; the engine's reply settles it.
            let n = apply_read_aloud(flags, fp);
            if let Some(st) = &mut self.st {
                st.flags = Flags {
                    digest: n.digest && n.auto,
                    ..n
                };
            }
            // The conversation's microphone and speech follow the press, not the save.
            ctx.raise(ShellEvent::of(VoiceFlagsSet {
                auto: fp.auto,
                conversation: fp.conv,
            }));
            let mut body = Map::new();
            for (k, v) in [
                ("ttsAutoSpeak", fp.auto),
                ("ttsConversation", fp.conv),
                ("ttsDigest", fp.digest),
            ] {
                if let Some(v) = v {
                    body.insert(k.to_owned(), json!(v));
                }
            }
            self.send_patch(ctx, Value::Object(body));
        }
    }

    /// An engine or URL change: shown at once, then settled by the engine's reply.
    fn on_patch(&mut self, ctx: &AreaCtx<'_>, p: Value) {
        if let Some(st) = &mut self.st {
            if let Some(v) = p.get("sttProvider").and_then(Value::as_str) {
                v.clone_into(&mut st.stt);
            }
            if let Some(v) = p.get("ttsProvider").and_then(Value::as_str) {
                v.clone_into(&mut st.tts);
                if v == "dots-tts" {
                    self.endpoints.reload(ctx);
                }
            }
        }
        self.send_patch(ctx, p);
    }
}

#[cfg(test)]
mod tests {
    use super::{FlagPatch, Flags, apply_read_aloud};

    include!("../../../../../../fixtures/lucid-ui/settings/knowvoice/golden.rs");

    fn o(c: char) -> Option<bool> {
        match c {
            't' => Some(true),
            'f' => Some(false),
            _ => None,
        }
    }

    #[test]
    fn debug_never_prints_the_elevenlabs_key() {
        let mut v = super::Voice::default();
        v.el_key.0 = "el-live-456".to_owned();
        let d = format!("{v:?}");
        assert!(
            !d.contains("el-live-456") && d.contains("<redacted>"),
            "{d}"
        );
    }

    #[test]
    fn read_aloud_matches_voice_flags_ts() {
        for (cur, patch, want) in READ_ALOUD {
            let cur = Flags {
                auto: cur[0],
                conv: cur[1],
                digest: cur[2],
            };
            let p: Vec<char> = patch.chars().collect();
            let fp = FlagPatch {
                auto: o(p[0]),
                conv: o(p[1]),
                digest: o(p[2]),
            };
            let got = apply_read_aloud(cur, fp);
            assert_eq!([got.auto, got.conv, got.digest], *want, "{cur:?} + {patch}");
        }
    }
}
