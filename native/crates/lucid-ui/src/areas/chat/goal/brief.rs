// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Engineering Update inside the goal form (P-BRIEF.3): the engine writes a brief from the
//! repo's logs; with a speech provider it also makes the podcast, which can be saved.

use std::fmt;
use std::path::PathBuf;

use egui::Ui;
use lucid_ui_kit::look::look;
use lucid_ui_kit::markdown::{self, Doc, prose::Ends};
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, NOTE};
use lucid_ui_kit::widgets::ToastOpts;
use serde_json::{Value as Json, json};

use super::super::transcript::prose;
use super::super::views::images::{decode_base64, downloads_dir, save_new};
use super::form::{Asker, Fetch, select};
use super::warn;
use super::wire::{self, Choice};
use crate::areas::{AreaCtx, EngineCall};

const PROVIDER_KEY: &str = "lucid.euProvider";
const PROVIDERS: [(&str, &str); 4] = [
    ("script-only", "Script only (no audio)"),
    (
        "elevenlabs",
        "ElevenLabs \u{b7} custom voices (uses your ElevenLabs key)",
    ),
    (
        "openai-tts",
        "ChatGPT \u{b7} OpenAI TTS (uses your OpenAI key)",
    ),
    ("local-tts", "Local TTS \u{b7} Kokoro (air-gap, no key)"),
];

#[derive(Debug)]
struct Written {
    counts: String,
    body: Doc,
}

/// The podcast's bytes, or why there are none.
enum Audio {
    Making,
    Made(Vec<u8>, &'static str),
    None(String),
}

impl fmt::Debug for Audio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Audio")
    }
}

#[derive(Debug)]
pub(super) struct Brief {
    provider: String,
    voice: String,
    /// Asked once per form, for `ElevenLabs`.
    voices: Option<Fetch<Vec<Choice>>>,
    written: Option<Fetch<Written>>,
    audio: Option<Audio>,
    /// Where Download saves; `None` is the user's Downloads folder.
    folder: Option<PathBuf>,
}

fn voices(v: &Json) -> Option<Vec<Choice>> {
    let favourite: Vec<&str> = v["favorites"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .collect();
    let mut all: Vec<(bool, Choice)> = v["voices"]
        .as_array()?
        .iter()
        .map(|o| {
            let value = wire::text(o, "voiceId");
            let fav = favourite.contains(&value.as_str());
            let star = if fav { "\u{2605} " } else { "" };
            let category = wire::text(o, "category");
            let tail = if category.is_empty() {
                String::new()
            } else {
                format!(" \u{b7} {category}")
            };
            let label = format!("{star}{}{tail}", wire::text(o, "name"));
            (fav, Choice { value, label })
        })
        .collect();
    all.sort_by_key(|(fav, _)| !fav);
    if all.is_empty() {
        return None;
    }
    let mut out = vec![Choice {
        value: String::new(),
        label: "default voice".into(),
    }];
    out.extend(all.into_iter().map(|(_, c)| c));
    Some(out)
}

impl Brief {
    pub(super) fn open(ctx: &AreaCtx<'_>) -> Self {
        let provider = ctx
            .prefs()
            .get(PROVIDER_KEY)
            .filter(|p| PROVIDERS.iter().any(|(id, _)| id == p))
            .unwrap_or_else(|| "script-only".into());
        Self {
            provider,
            voice: String::new(),
            voices: None,
            written: None,
            audio: None,
            folder: None,
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, ask: &Asker, ctx: &AreaCtx<'_>) {
        egui::CollapsingHeader::new(
            "Engineering Update \u{b7} exec brief + podcast from your repo logs",
        )
        .id_salt("goal-brief")
        .show(ui, |ui| self.body(ui, ask, ctx));
    }

    fn body(&mut self, ui: &mut Ui, ask: &Asker, ctx: &AreaCtx<'_>) {
        let l = look(ui.ctx());
        let width = (ui.available_width() - 80.0).max(120.0);
        let options = PROVIDERS.map(|(v, t)| Choice {
            value: v.into(),
            label: t.into(),
        });
        ui.horizontal(|ui| {
            LABEL.line_label(ui, "Audio", l.txt_2);
            if select(ui, "Audio", &mut self.provider, &options, width) {
                let _ = ctx.prefs().set(PROVIDER_KEY, &self.provider);
            }
        });
        if self.provider == "elevenlabs" {
            if self.voices.is_none() {
                self.voices = Some(Fetch::Loading);
                let call = EngineCall::get("/api/voices?provider=elevenlabs");
                ask.data(ctx, call, |f, d, _| {
                    let note = d.as_ref().ok().map(|v| wire::text(v, "note"));
                    f.brief_mut().voices = Some(match Fetch::of(d, voices) {
                        Fetch::Failed(why) => {
                            Fetch::Failed(note.filter(|n| !n.is_empty()).unwrap_or(why))
                        }
                        other => other,
                    });
                });
            }
            ui.horizontal(|ui| {
                LABEL.line_label(ui, "Voice", l.txt_2);
                match &self.voices {
                    Some(Fetch::Ready(list)) => {
                        select(ui, "Voice", &mut self.voice, list, width);
                    }
                    Some(Fetch::Failed(why)) => {
                        CAPTION.line_label(ui, &format!("No voices: {why}"), l.txt_4);
                    }
                    _ => {
                        CAPTION.line_label(ui, "Reading voices\u{2026}", l.txt_4);
                    }
                }
            });
        }
        if let Some(cost) = match self.provider.as_str() {
            "elevenlabs" => Some(
                "ElevenLabs is billed per character - this brief costs about $0.10 (~10\u{a2}) each time you Generate.",
            ),
            "openai-tts" => Some(
                "OpenAI TTS is billed per character - this brief costs about $0.10 each time you Generate.",
            ),
            _ => None,
        } {
            NOTE.label(ui, cost, l.txt_3);
        }
        let busy = matches!(self.written, Some(Fetch::Loading))
            || matches!(self.audio, Some(Audio::Making));
        if busy {
            NOTE.label(ui, "Generating\u{2026}", l.txt_3);
        } else if ui
            .add(
                Button::new("Generate update now")
                    .icon("bolt")
                    .kind(ButtonKind::Ok),
            )
            .clicked()
        {
            self.generate(ask, ctx);
        }
        match &self.written {
            Some(Fetch::Failed(why)) => {
                NOTE.label(ui, &format!("Could not generate: {why}"), l.amber);
            }
            Some(Fetch::Ready(w)) => {
                CAPTION.label(ui, &w.counts, l.txt_2);
                match &self.audio {
                    Some(Audio::Making) => {
                        NOTE.label(ui, "Synthesizing podcast audio\u{2026}", l.txt_3);
                    }
                    Some(Audio::None(why)) => {
                        NOTE.label(ui, &format!("Audio not generated - {why}."), l.amber);
                    }
                    Some(Audio::Made(bytes, ext)) => {
                        let label = format!("Download {}", ext.to_uppercase());
                        if ui.add(Button::new(&label).icon("download")).clicked() {
                            download(self.folder.clone(), ext, bytes, ctx);
                        }
                    }
                    None => {}
                }
                prose(ui, &w.body, Ends::Trim);
            }
            _ => {}
        }
    }

    fn generate(&mut self, ask: &Asker, ctx: &AreaCtx<'_>) {
        self.written = Some(Fetch::Loading);
        self.audio = None;
        ask.data(ctx, EngineCall::get("/api/brief"), |f, d, ctx| {
            let written = Fetch::of(d, |v| {
                let body = markdown::parse(v["brief"].as_str()?);
                let counts = v["counts"]
                    .as_object()?
                    .iter()
                    .map(|(k, n)| format!("{n} {k}"))
                    .collect::<Vec<_>>()
                    .join(" \u{b7} ");
                Some(Written { counts, body })
            });
            let ok = written.ready().is_some();
            let brief = f.brief_mut();
            brief.written = Some(written);
            if !ok || brief.provider == "script-only" {
                return;
            }
            brief.audio = Some(Audio::Making);
            let mut body = json!({ "provider": brief.provider });
            if !brief.voice.is_empty() {
                body["voiceId"] = brief.voice.as_str().into();
            }
            let call = EngineCall::post("/api/brief/audio", body.to_string());
            f.ask.data(ctx, call, |f, d, _| {
                f.brief_mut().audio = Some(audio(d));
            });
        });
    }
}

fn audio(d: Result<Json, String>) -> Audio {
    let v = match d {
        Ok(v) => v,
        Err(why) => return Audio::None(why),
    };
    let bytes = v["audioB64"]
        .as_str()
        .filter(|s| !s.is_empty())
        .and_then(decode_base64);
    let ext = if wire::text(&v, "mime").contains("wav") {
        "wav"
    } else {
        "mp3"
    };
    bytes.map_or_else(
        || {
            let note = wire::text(&v, "note");
            Audio::None(if note.is_empty() {
                "the TTS endpoint was unreachable".into()
            } else {
                note
            })
        },
        |b| Audio::Made(b, ext),
    )
}

fn download(folder: Option<PathBuf>, ext: &str, bytes: &[u8], ctx: &AreaCtx<'_>) {
    let saved = folder.or_else(downloads_dir).map_or_else(
        || Err("No Downloads folder.".to_owned()),
        |dir| {
            save_new(&dir, &format!("engineering-update.{ext}"), bytes).map_err(|e| e.to_string())
        },
    );
    match saved {
        Ok(path) => ctx.toast(ToastOpts::new("Saved", path.display().to_string())),
        Err(why) => warn(ctx, "Not saved", why),
    }
}
