// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `POST /api/brief/audio`: the podcast of the last brief. Each turn of the script is one `POST /api/tts/speak` to the
//! engine that owns the group `voice`, which holds the keys, applies the lockdown and audits its refusals. The parts
//! are joined here: WAV as `lucid_media::tts_backend` does it, MP3 one after the other.

use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hyper::Method;
use hyper::body::Bytes;
use lucid_features::brief::engineering_update::{PodcastScript, build_podcast_script};
use lucid_media::tts_backend::concat_wav;
use lucid_settings::change::Object;
use serde::Serialize;
use serde_json::Value;

use super::{Answer, Reports, internal_error, json, posted};
use crate::log::log;

const WAV: &str = "audio/wav";
const MP3: &str = "audio/mpeg";

/// The reasons `/api/tts/speak` gives for a key that is not set (`ttsEngineStatus`), and what this route says then.
const NO_KEY: [(&str, &str); 3] = [
    (
        "Add your ElevenLabs API key in Settings \u{2192} Voice.",
        "Add your ElevenLabs API key (Settings \u{2192} Voice) to use ElevenLabs TTS.",
    ),
    (
        "Add your OpenAI API key in Providers \u{2192} OpenAI.",
        NO_OPENAI_KEY,
    ),
    (
        "A ChatGPT sign-in can't reach OpenAI's speech API \u{2014} it needs a platform API key (sk-\u{2026}). Add one \
         in Providers \u{2192} OpenAI, or use ElevenLabs / Kokoro.",
        NO_OPENAI_KEY,
    ),
];
const NO_OPENAI_KEY: &str = "Add your OpenAI API key (Providers \u{2192} OpenAI) to use ChatGPT TTS, or choose Local TTS \
                             (Kokoro) / ElevenLabs.";
const NO_DGX_VOICE: &str = "Pick one of your DGX voices first (Settings \u{2192} Voice).";

#[derive(Serialize)]
struct Heard {
    ok: bool,
    data: Spoken,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Spoken {
    note: String,
    audio_b64: Option<String>,
    mime: &'static str,
    turns: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    blocked: Option<bool>,
}

/// Nothing was spoken and nothing went wrong: the user has something to set.
fn told(note: &str) -> Answer {
    json(&Heard {
        ok: true,
        data: Spoken {
            note: note.to_owned(),
            audio_b64: None,
            mime: WAV,
            turns: 0,
            blocked: None,
        },
        error: None,
    })
}

/// There is no audio, for the reason `note`; `blocked` is told when the lockdown refused.
fn failed(note: String, turns: usize, blocked: Option<bool>) -> Answer {
    json(&Heard {
        ok: false,
        error: Some(note.clone()),
        data: Spoken {
            note,
            audio_b64: None,
            mime: WAV,
            turns,
            blocked,
        },
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Speak<'a> {
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    voice_id: Option<&'a str>,
    provider: &'static str,
}

/// Who speaks with which voice, and where the speech comes from.
struct Voices {
    provider: &'static str,
    host: Option<String>,
    engineer: Option<String>,
    /// The speech server, for the note; `None` for `ElevenLabs`.
    base: Option<String>,
}

impl Voices {
    /// The route's choice among the picked voice, the stored ones and the engine's own.
    fn chosen(
        provider: &'static str,
        picked: &str,
        settings: &Object,
        var: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let text = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        };
        // `voiceSettings()`: the voice is remembered per engine, ElevenLabs' also on its own.
        let stored_for = text("ttsProvider").unwrap_or("elevenlabs");
        let stored = settings
            .get("ttsVoices")
            .and_then(|v| v.get(stored_for))
            .and_then(Value::as_str)
            .or_else(|| text("ttsVoice").filter(|_| stored_for == "elevenlabs"))
            .filter(|v| !v.is_empty());
        let favorites: Vec<&str> = settings
            .get("ttsVoiceFavorites")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|v| !v.is_empty())
            .collect();
        let chosen = Some(picked)
            .filter(|p| !p.is_empty())
            .or(stored)
            .or_else(|| favorites.first().copied());
        // The next favorite for the second speaker, else the host's voice again.
        let other = favorites
            .iter()
            .copied()
            .find(|id| Some(*id) != chosen)
            .or(chosen);
        let (host, engineer, base) = match provider {
            "dots-tts" => {
                let url = text("dotsTtsUrl").map(str::to_owned);
                let url = url.or_else(|| var("LUCID_DOTS_TTS_URL"));
                (
                    chosen,
                    other,
                    Some(url.unwrap_or_else(|| "http://127.0.0.1:8084".to_owned())),
                )
            }
            "local-tts" => (
                Some("af_heart"),
                Some("am_onyx"),
                Some(var("LUCID_TTS_URL").unwrap_or_else(|| "http://localhost:8880".to_owned())),
            ),
            "elevenlabs" => (chosen, other, None),
            _ => (
                Some("nova"),
                Some("onyx"),
                Some(var("OPENAI_TTS_URL").unwrap_or_else(|| "https://api.openai.com".to_owned())),
            ),
        };
        Self {
            provider,
            host: host.map(str::to_owned),
            engineer: engineer.map(str::to_owned),
            base,
        }
    }

    fn of(&self, speaker: &str) -> Option<&str> {
        match speaker {
            "Engineer" => self.engineer.as_deref(),
            _ => self.host.as_deref(),
        }
    }
}

/// The spoken turns.
#[derive(Default)]
struct Parts {
    audio: Vec<Vec<u8>>,
    mp3: usize,
}

impl Parts {
    /// The answer with all turns joined.
    fn joined(self, voices: &Voices) -> Answer {
        let turns = self.audio.len();
        let mp3 = turns > 0 && self.mp3 == turns;
        let (audio, mime, format) = if mp3 {
            (Ok(self.audio.concat()), MP3, "MP3")
        } else {
            let parts: Vec<&[u8]> = self.audio.iter().map(Vec::as_slice).collect();
            (concat_wav(&parts), WAV, "WAV")
        };
        let via = voices.base.as_ref().map_or_else(
            || "ElevenLabs".to_owned(),
            |base| format!("{}/v1/audio/speech", base.strip_suffix('/').unwrap_or(base)),
        );
        match audio {
            Ok(audio) => json(&Heard {
                ok: true,
                data: Spoken {
                    note: format!(
                        "synthesized {turns} turn(s) via {via} \u{2192} {} bytes {format}",
                        audio.len()
                    ),
                    audio_b64: Some(STANDARD.encode(&audio)),
                    mime,
                    turns,
                    blocked: None,
                },
                error: None,
            }),
            Err(e) => {
                let engine = if voices.base.is_some() {
                    "TTS"
                } else {
                    "ElevenLabs TTS"
                };
                failed(
                    format!("{engine} unavailable ({e}); returning script only"),
                    turns,
                    None,
                )
            }
        }
    }
}

impl Reports {
    /// The podcast of the last brief, or of the current workspace, and the voices that speak it. Blocks.
    fn script(
        &self,
        provider: &'static str,
        picked: &str,
    ) -> Result<(PodcastScript, Voices), Answer> {
        let last = self.last_or_workspace()?;
        let settings = self.settings().map_err(|e| {
            log(format_args!("reports: the settings cannot be read: {e}"));
            internal_error()
        })?;
        let voices = Voices::chosen(provider, picked, &settings, |name| {
            self.config.var(name).map(str::to_owned)
        });
        Ok((build_podcast_script(&last.update, last.role), voices))
    }

    pub(super) async fn audio(self: &Arc<Self>, body: Bytes) -> Result<Answer, String> {
        let Some(body) = posted(&body) else {
            return Ok(internal_error());
        };
        let provider = match body.get("provider").and_then(Value::as_str) {
            Some("local-tts") => "local-tts",
            Some("elevenlabs") => "elevenlabs",
            Some("dots-tts") => "dots-tts",
            _ => "openai-tts",
        };
        let made = self
            .blocking(move |reports| {
                let picked = body
                    .get("voiceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                reports.script(provider, picked)
            })
            .await?;
        let (script, voices) = match made {
            Ok(made) => made,
            Err(answer) => return Ok(answer),
        };
        let turns = script.turns.len();
        let mut parts = Parts::default();
        for turn in &script.turns {
            let speak = Speak {
                text: &turn.text,
                voice_id: voices.of(&turn.speaker),
                provider: voices.provider,
            };
            let speak = serde_json::to_vec(&speak).map_err(|e| e.to_string())?;
            let (status, reply) = match self.ask(Method::POST, "/api/tts/speak", speak.into()).await
            {
                Ok(reply) => reply,
                Err(refusal) => return Ok(Answer::Refused(refusal)),
            };
            let reply: Value = serde_json::from_slice(&reply).unwrap_or(Value::Null);
            let data = &reply["data"];
            let note = data["note"]
                .as_str()
                .filter(|n| !n.is_empty())
                .or_else(|| reply["error"].as_str());
            // The lockdown is asked before anything else, so its refusal comes on the first turn.
            if data["blocked"] == true {
                return Ok(failed(note.unwrap_or_default().to_owned(), 0, Some(true)));
            }
            if voices.provider == "dots-tts" && voices.host.is_none() {
                return Ok(told(NO_DGX_VOICE));
            }
            let audio = data["audioB64"]
                .as_str()
                .and_then(|audio| STANDARD.decode(audio).ok());
            let Some(audio) = audio else {
                if let Some((_, ours)) = NO_KEY.iter().find(|(theirs, _)| note == Some(*theirs)) {
                    return Ok(told(ours));
                }
                let note = note.map_or_else(
                    || format!("the voice engine answered status {}", status.as_u16()),
                    str::to_owned,
                );
                return Ok(failed(note, turns, None));
            };
            parts.mp3 += usize::from(data["mime"] == MP3);
            parts.audio.push(audio);
        }
        tokio::task::spawn_blocking(move || parts.joined(&voices))
            .await
            .map_err(|e| format!("the audio was not joined: {e}"))
    }
}
