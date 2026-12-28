// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What the voice slice draws: the mic (`#ctMic`), the voice chip and popover (`voicePopHtml`),
//! the speaking strip (`#ctSpeak`) and a reply's Read aloud button (`[data-msg-speak]`).
//! The equalizer of the original is not drawn.

use egui::{Button, Rect, Sense, Ui, UiBuilder, vec2};
use lucid_api::voice::{TtsEngineView, TtsProvider, VoiceListView, VoiceSettingsPatch};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::popover_place::Side;
use lucid_ui_kit::widgets::{Popover, ToastAction, ToastOpts, ToastTone, button, one_line_label};

use super::Part;
use crate::areas::AreaCtx;
use crate::areas::chat::transcript::AssistantTurn;

/// The engines before the first voice list (`TTS_PROVIDERS`).
const ENGINES: [(TtsProvider, &str); 4] = [
    (TtsProvider::Elevenlabs, "ElevenLabs"),
    (TtsProvider::OpenaiTts, "OpenAI"),
    (TtsProvider::LocalTts, "Local (Kokoro)"),
    (TtsProvider::DotsTts, "dots.tts (DGX)"),
];

const MODIFIER: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

/// What the popover's presses ask for.
enum Act {
    Patch(VoiceSettingsPatch, bool),
    Unavailable(String, String),
    Test,
    Settings,
}

impl Part {
    fn engine_label(&self) -> &'static str {
        let id = self.settings.as_ref().map(|s| s.tts_provider);
        ENGINES
            .iter()
            .find(|(p, _)| Some(*p) == id)
            .map_or("The speech engine", |(_, l)| l)
    }

    pub(super) fn mic_button(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let tip = format!(
            "Dictate \u{b7} {MODIFIER}+D|Click (or {MODIFIER}+D in the box) for hands-free dictation - your words land as you pause, and it stops on a longer silence. Click again to stop early. (Settings \u{2192} Voice sets the engine.)"
        );
        let recording = self.mic.session.is_some();
        let r = ui.add(
            IconButton::new("mic", &tip)
                .kind(IconButtonKind::Tool)
                .selected(recording),
        );
        if recording {
            // `.ctool.recording`.
            let red = look(ui.ctx()).red;
            ui.painter()
                .rect_stroke(r.rect, 8, (1.5, red), egui::StrokeKind::Inside);
        }
        if r.clicked() {
            self.toggle_mic(false, ctx);
        }
        if let Some(s) = &self.mic.session {
            s.wave_ui(ui);
        }
    }

    pub(super) fn voice_chip(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let engine = self.engine_label();
        let tip = if self.conversation() {
            format!(
                "Voice - conversation mode|{engine} reads each reply aloud, then the mic opens by itself so you can just answer. A few seconds of silence sends your turn. Click to change the engine or the voice."
            )
        } else if self.auto() {
            format!(
                "Voice - auto-speak on|Replies are read aloud as they stream, via {engine}. Click to change the engine or the voice."
            )
        } else {
            "Voice - read aloud|Replies are spoken only when you click a reply's speaker button. Click to pick the engine and voice.".to_owned()
        };
        let r = ui.add(
            IconButton::new("volume", &tip)
                .kind(IconButtonKind::Tool)
                .selected(self.auto()),
        );
        if r.clicked() {
            self.pop.open = !self.pop.open;
            if self.pop.open {
                self.load_settings(ctx);
                self.load_voices(ctx);
            }
        }
        if !self.pop.open {
            return;
        }
        let mut open = true;
        let mut act = None;
        Popover::new("voice-pop")
            .prefer(Side::Above)
            .width(366.0)
            .show(ui.ctx(), r.rect, &mut open, |ui| act = self.popover_ui(ui));
        self.pop.open = open;
        match act {
            Some(Act::Patch(p, reload)) => {
                self.patch(p, ctx);
                if reload {
                    self.load_voices(ctx);
                }
            }
            Some(Act::Unavailable(label, reason)) => {
                let action = ToastAction::new("Voice settings");
                self.to_settings = Some(action.clone());
                ctx.toast(
                    ToastOpts::new(format!("{label} isn't ready"), reason)
                        .tone(ToastTone::Warn)
                        .action(action)
                        .action(ToastAction::new("OK"))
                        .timeout(9000.0),
                );
            }
            Some(Act::Test) => {
                self.hush();
                self.noted = false;
                // Entry `usize::MAX` is no reply: the test line has no button of its own.
                self.read_aloud(
                    usize::MAX,
                    "This is the voice I'll use to read replies aloud.",
                );
            }
            Some(Act::Settings) => {
                self.pop.open = false;
                Self::open_settings(ctx);
            }
            None => {}
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one card, top to bottom as `voicePopHtml`"
    )]
    fn popover_ui(&self, ui: &mut Ui) -> Option<Act> {
        let l = look(ui.ctx());
        let mut act = None;
        let (auto, conv) = (self.auto(), self.conversation());
        let state = match (auto, conv) {
            (_, true) => "conversation",
            (true, _) => "auto-speak on",
            _ => "manual",
        };
        CAPTION.line_label(ui, &format!("READ ALOUD  {state}"), l.txt_3);
        let Some(settings) = &self.settings else {
            one_line_label(ui, "Couldn't reach the voice settings.");
            return button(ui, "Voice settings")
                .clicked()
                .then_some(Act::Settings);
        };
        let mut on = auto;
        if ui
            .checkbox(&mut on, "Speak replies as they stream")
            .changed()
        {
            let mut p = VoiceSettingsPatch::new();
            p.tts_auto_speak = Some(on);
            act = Some(Act::Patch(p, false));
        }
        CAPTION.label(
            ui,
            "Audio starts after the first sentence. A cloud engine sends the reply text to that provider.",
            l.txt_4,
        );
        let mut talking = conv;
        if ui
            .add_enabled(auto, egui::Checkbox::new(&mut talking, "Conversation mode"))
            .changed()
        {
            let mut p = VoiceSettingsPatch::new();
            p.tts_conversation = Some(talking);
            act = Some(Act::Patch(p, false));
        }
        CAPTION.label(
            ui,
            if auto {
                "The mic opens when the reply finishes; a few seconds of silence sends your turn."
            } else {
                "Needs \u{201c}Speak replies as they stream\u{201d} above."
            },
            l.txt_4,
        );
        ui.add_space(8.0);
        CAPTION.line_label(ui, "ENGINE", l.txt_3);
        let data = self.pop.data.as_ref();
        let current = settings.tts_provider;
        let mut blocked = None;
        match data.filter(|d| !d.engines.is_empty()) {
            Some(d) => {
                for e in &d.engines {
                    if e.id == current && !e.ready {
                        blocked = Some(e.reason.as_str());
                    }
                    if let Some(a) = engine_row(ui, e, current) {
                        act = Some(a);
                    }
                }
            }
            None => {
                for (id, label) in ENGINES {
                    if ui.add(Button::selectable(id == current, label)).clicked() && id != current {
                        act = Some(pick_engine(id));
                    }
                }
            }
        }
        if let Some(why) = blocked {
            ui.colored_label(l.red, why);
        }
        ui.add_space(8.0);
        CAPTION.line_label(ui, "VOICE", l.txt_3);
        if self.pop.loading {
            one_line_label(ui, "loading voices\u{2026}");
        } else if let Some(d) = data {
            if d.voices.is_empty() {
                let note = d.note.as_deref().filter(|n| !n.is_empty());
                one_line_label(ui, note.unwrap_or("This engine has no voices to list."));
            } else if let Some(id) = voice_rows(ui, d, &settings.tts_voice) {
                let mut p = VoiceSettingsPatch::new();
                p.tts_voice = Some(id);
                act = Some(Act::Patch(p, false));
            }
            if let Some(n) = d.note.as_deref().filter(|_| !d.voices.is_empty()) {
                CAPTION.label(ui, n, l.txt_4);
            }
        } else {
            one_line_label(ui, "Couldn't reach the voice list.");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(blocked.is_none(), Button::new("Test voice"))
                .clicked()
            {
                act = Some(Act::Test);
            }
            if button(ui, "Voice settings").clicked() {
                act = Some(Act::Settings);
            }
        });
        act
    }

    /// `#ctSpeak`, while speech is queued, being made or playing.
    pub(super) fn speaking_strip(&mut self, ui: &mut Ui) {
        if !self.queue.busy() {
            return;
        }
        let l = look(ui.ctx());
        let label = if self.queue.speaking() {
            "Speaking"
        } else {
            "Synthesizing"
        };
        let (dot, _) = ui.allocate_exact_size(vec2(7.0, 26.0), Sense::hover());
        ui.painter().circle_filled(dot.center(), 3.5, l.accent_2);
        CAPTION.line_label(ui, label, l.txt_3);
        let stop = IconButton::new("close", "Stop reading aloud").glyph_size(12.0);
        if ui.add(stop).clicked() {
            self.hush();
        }
    }

    /// The reply's speaker button (`[data-msg-speak]`, last of `.msg-actions`), at the top right
    /// of `row` while the pointer is over it. Returns the width it takes with its gap.
    pub(super) fn read_button(
        &mut self,
        ui: &mut Ui,
        i: usize,
        turn: &AssistantTurn,
        row: Rect,
    ) -> f32 {
        const SIZE: f32 = 27.0;
        if turn.is_live() || turn.text().trim().is_empty() {
            return 0.0;
        }
        let at = Rect::from_min_size(
            egui::pos2(row.right() - SIZE, row.top() - 3.0),
            vec2(SIZE, SIZE),
        );
        let using = self.manual == Some(i);
        let hovered = ui.rect_contains_pointer(row);
        let tip = if using {
            "Stop reading"
        } else {
            "Read aloud|Speak this reply (Settings \u{2192} Voice sets the engine)"
        };
        let glyph = match (using, self.queue.speaking()) {
            (true, true) => "close",
            (true, false) => "refresh",
            _ => "volume",
        };
        let mut child = ui.new_child(UiBuilder::new().max_rect(at).id_salt(("read-aloud", i)));
        // Always there for the keyboard and a screen reader, painted when wanted.
        if !(hovered || using) {
            child.set_opacity(0.0);
        }
        if child
            .add(IconButton::new(glyph, tip).kind(IconButtonKind::Boxed))
            .clicked()
        {
            self.clicked = Some((i, turn.text().to_owned()));
        }
        SIZE + 6.0
    }
}

fn pick_engine(id: TtsProvider) -> Act {
    let mut p = VoiceSettingsPatch::new();
    p.tts_provider = Some(id);
    Act::Patch(p, true)
}

/// One engine: an engine that cannot speak says why instead of being picked.
fn engine_row(ui: &mut Ui, e: &TtsEngineView, current: TtsProvider) -> Option<Act> {
    let meta = if !e.ready {
        "needs setup"
    } else if e.cloud {
        "cloud"
    } else {
        "offline"
    };
    let text = format!("{}  \u{b7}  {meta}", e.label);
    let r = ui
        .add(Button::selectable(e.id == current, text).truncate())
        .on_hover_text(if e.ready { &e.blurb } else { &e.reason });
    if !r.clicked() {
        return None;
    }
    if !e.ready {
        return Some(Act::Unavailable(e.label.clone(), e.reason.clone()));
    }
    (e.id != current).then(|| pick_engine(e.id))
}

/// The voices, favorites first; the one pressed.
fn voice_rows(ui: &mut Ui, d: &VoiceListView, chosen: &str) -> Option<String> {
    let mut picked = None;
    let favorite = |id: &str| d.favorites.iter().any(|f| f == id);
    let l = look(ui.ctx());
    let any = d.voices.iter().any(|v| favorite(&v.voice_id));
    egui::ScrollArea::vertical()
        .id_salt("voice-list")
        .max_height(200.0)
        .show(ui, |ui| {
            for first in [true, false] {
                if any {
                    let head = if first { "Favorites" } else { "All voices" };
                    CAPTION.line_label(ui, head, l.txt_4);
                }
                for v in &d.voices {
                    if favorite(&v.voice_id) != first {
                        continue;
                    }
                    let text = match &v.category {
                        Some(c) => format!("{}  \u{b7}  {c}", v.name),
                        None => v.name.clone(),
                    };
                    let r = ui.add(Button::selectable(v.voice_id == chosen, text).truncate());
                    if r.clicked() {
                        picked = Some(v.voice_id.clone());
                    }
                }
            }
        });
    picked
}
