// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Voice on the main composer: read-aloud (`speak*` and `updateVoiceChip` in app.ts), the voice
//! chip and its popover, and hands-free dictation (`dictation_mic.ts`).
//!
//! No audio device is opened before the user presses something (or turns auto-speak on and a reply
//! arrives), each is released when its clip or session ends, and nothing is polled while idle.

mod dictate;
mod speech;
mod ui;

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use egui::{Key, Modifiers, Rect, Ui};
use lucid_api::voice::{
    Speech, SttProvider, Transcript, TtsProvider, VoiceDigest, VoiceListView, VoiceSettingsPatch,
    VoiceSettingsView, WhisperActionView, WhisperStatusView,
};
use lucid_audio::{Audio, AudioError, System};
use lucid_ui_kit::widgets::{ToastAction, ToastOpts, ToastTone};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use self::dictate::Session;
use self::speech::{Queue, clean, cut, take_chunks};
use super::ChatArea;
use super::events::ChatEvent;
use super::parts::ChatPart;
use super::transcript::{AssistantTurn, Entry};
use crate::areas::{AreaCtx, AreaId, EngineCall, ShellEvent};
use crate::dictation::{SttResult, merge_transcript, stt_failure_message};

/// Below this a digest costs more than it saves (`spoken_digest.ts`).
const DIGEST_MIN_CHARS: usize = 360;

/// The voice settings were saved elsewhere (the Settings card): the composer reads them again, so
/// an open microphone follows a change at once. Raise it with [`ShellEvent::of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceSettingsSaved;

/// A read-aloud switch was pressed elsewhere (the Settings card), before its save is through: the
/// composer applies it at once, as for its own switches (`applyVoicePatch`). Raise it with
/// [`ShellEvent::of`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceFlagsSet {
    /// Auto-speak, if it was pressed.
    pub auto: Option<bool>,
    /// Conversation mode, if it was pressed.
    pub conversation: Option<bool>,
}

/// What an engine call answered; `None` is a failure, never an empty success.
#[derive(Debug)]
enum Msg {
    Settings(Option<VoiceSettingsView>),
    Saved(u64, Option<VoiceSettingsView>),
    /// A read, with its own number and the number of the last change when it was asked.
    Read(u64, u64, Option<VoiceSettingsView>),
    Voices(u64, Option<VoiceListView>),
    Speech(u64, Option<Speech>),
    Digest(u64, String, Option<VoiceDigest>),
    Heard(u64, Option<Transcript>),
    Whisper(String, Option<WhisperStatusView>),
    Started(Option<WhisperActionView>),
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// Calls the engine; `wrap` turns the envelope's `data` into the message.
fn call<T: DeserializeOwned + 'static>(
    inbox: &Inbox,
    ctx: &AreaCtx<'_>,
    call: EngineCall,
    wrap: impl FnOnce(Option<T>) -> Msg + Send + 'static,
) {
    let inbox = Arc::clone(inbox);
    ctx.engine().call(
        call,
        Box::new(move |reply| {
            let data = reply
                .ok()
                .and_then(|body| serde_json::from_str::<Value>(&body).ok())
                .filter(|v| v.get("ok") != Some(&Value::Bool(false)))
                .and_then(|mut v| v.get_mut("data").map(Value::take))
                .and_then(|d| serde_json::from_value(d).ok());
            inbox
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(wrap(data));
        }),
    );
}

/// The read-aloud of one turn.
#[derive(Debug, Default)]
struct Turn {
    /// The thread entry a live stream is answering; restored history is never read out.
    entry: Option<usize>,
    /// Its tail has been handed over.
    done: bool,
    cursor: usize,
    fed: usize,
}

/// The popover's state.
#[derive(Debug, Default)]
struct Pop {
    open: bool,
    /// Counts voice-list requests; only the newest answer lands.
    asked: u64,
    loading: bool,
    data: Option<VoiceListView>,
}

/// The microphone and the clips still being transcribed.
#[derive(Debug, Default)]
struct Mic {
    session: Option<Session>,
    /// Bumped when what was heard must not land any more.
    run: u64,
    pending: usize,
    /// A silence ended the last session: conversation mode sends once its words have landed.
    send_after: bool,
    warned: bool,
    /// The failure toast's buttons.
    start: Option<ToastAction>,
    settings: Option<ToastAction>,
}

/// The voice slice of the conversation.
#[derive(Debug)]
pub(super) struct Part {
    audio: Rc<dyn Audio>,
    inbox: Inbox,
    /// Clips the sound card finished, filled from its thread.
    ended: Arc<Mutex<Vec<u64>>>,
    egui: Option<egui::Context>,
    settings: Option<VoiceSettingsView>,
    asked: bool,
    writes: u64,
    reads: u64,
    queue: Queue,
    /// The reply whose Read aloud button is in use.
    manual: Option<usize>,
    /// The one "nothing came back" toast of this run was shown.
    noted: bool,
    /// Its "Voice settings" button.
    to_settings: Option<ToastAction>,
    turn: Turn,
    /// The thread's newest prompt: a new one silences the last reply at once (`send`).
    prompt: Option<usize>,
    pop: Pop,
    mic: Mic,
    /// A Read aloud press, taken after the thread drew.
    clicked: Option<(usize, String)>,
}

impl Default for Part {
    fn default() -> Self {
        Self {
            audio: Rc::new(System),
            inbox: Inbox::default(),
            ended: Arc::default(),
            egui: None,
            settings: None,
            asked: false,
            writes: 0,
            reads: 0,
            queue: Queue::default(),
            manual: None,
            noted: false,
            to_settings: None,
            turn: Turn::default(),
            prompt: None,
            pop: Pop::default(),
            mic: Mic::default(),
            clicked: None,
        }
    }
}

impl Part {
    fn auto(&self) -> bool {
        self.settings.as_ref().is_some_and(|s| s.tts_auto_speak)
    }

    fn conversation(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| s.tts_auto_speak && s.tts_conversation)
    }

    fn load_settings(&mut self, ctx: &AreaCtx<'_>) {
        self.asked = true;
        self.reads += 1;
        let (n, seq) = (self.reads, self.writes);
        call(
            &self.inbox,
            ctx,
            EngineCall::get("/api/voice-settings"),
            move |v| Msg::Read(n, seq, v),
        );
    }

    /// Auto-speak and conversation mode as stored, not as they act together.
    fn flags(&self) -> (bool, bool) {
        self.settings
            .as_ref()
            .map_or((false, false), |s| (s.tts_auto_speak, s.tts_conversation))
    }

    /// Stops what a flag that went off since `before` kept going (`enforceReadAloud`): speech
    /// without auto-speak, the microphone without conversation mode.
    fn enforce(&mut self, before: (bool, bool)) {
        let now = self.flags();
        if before.0 && !now.0 {
            self.hush();
        }
        if before.1 && !now.1 {
            self.drop_mic();
        }
    }

    /// Takes the engine's settings and stops what they switch off.
    fn adopt(&mut self, v: VoiceSettingsView) {
        let before = self.flags();
        self.settings = Some(v);
        self.enforce(before);
    }

    /// Applies pressed read-aloud switches at once; reads under way are older than this change.
    fn set_flags(&mut self, auto: Option<bool>, conversation: Option<bool>) {
        let (auto, conversation) = coupled(auto, conversation);
        let before = self.flags();
        if let Some(s) = &mut self.settings {
            s.tts_auto_speak = auto.unwrap_or(before.0);
            s.tts_conversation = conversation.unwrap_or(before.1);
        }
        self.enforce(before);
        self.writes += 1;
    }

    fn open_settings(ctx: &AreaCtx<'_>) {
        ctx.open(AreaId::Settings);
        ctx.raise(ShellEvent::SettingsTarget("voice"));
    }

    /// Silences speech and forgets what was queued.
    fn hush(&mut self) {
        self.queue.stop();
        self.manual = None;
    }

    /// Applies a click at once, then saves it (`applyVoicePatch`): a streaming reply must already
    /// see "off" while the save is on its way.
    fn patch(&mut self, mut patch: VoiceSettingsPatch, ctx: &AreaCtx<'_>) {
        (patch.tts_auto_speak, patch.tts_conversation) =
            coupled(patch.tts_auto_speak, patch.tts_conversation);
        let flags = patch.tts_auto_speak.is_some() || patch.tts_conversation.is_some();
        if flags {
            patch.tts_read_aloud_chosen = Some(true);
        }
        if let Some(s) = &mut self.settings {
            if let Some(p) = patch.tts_provider {
                s.tts_provider = p;
            }
            if let Some(v) = &patch.tts_voice {
                s.tts_voice.clone_from(v);
            }
        }
        self.set_flags(patch.tts_auto_speak, patch.tts_conversation);
        let seq = self.writes;
        let Ok(body) = serde_json::to_string(&patch) else {
            return;
        };
        call(
            &self.inbox,
            ctx,
            EngineCall::post("/api/voice-settings", body),
            move |v: Option<VoiceSettingsView>| match v {
                Some(v) => Msg::Saved(seq, Some(v)),
                None => Msg::Settings(None),
            },
        );
    }

    fn load_voices(&mut self, ctx: &AreaCtx<'_>) {
        self.pop.asked += 1;
        self.pop.loading = true;
        let n = self.pop.asked;
        let id = self
            .settings
            .as_ref()
            .and_then(|s| provider_id(s.tts_provider));
        let path = id.map_or_else(
            || "/api/voices".to_owned(),
            |id| format!("/api/voices?provider={id}"),
        );
        call(&self.inbox, ctx, EngineCall::get(path), move |v| {
            Msg::Voices(n, v)
        });
    }

    /// Queues one span of the reply (`speechSay`).
    fn say(&mut self, raw: &str) {
        let text = clean(raw);
        if text.is_empty() {
            return;
        }
        if self.manual.is_some() {
            self.hush();
        }
        self.queue.say(cut(&text, 4000).to_owned());
    }

    /// The Read aloud button of the reply at `i`: speaks it whole, or stops.
    fn read_aloud(&mut self, i: usize, text: &str) {
        let again = self.manual == Some(i);
        self.hush();
        if again {
            return;
        }
        let text = clean(text);
        if !text.is_empty() {
            self.noted = false;
            self.manual = Some(i);
            self.queue.say(cut(&text, 8000).to_owned());
        }
    }

    /// Hands the growing answer to the queue (`speechFeed`, `speakDigestTail`).
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "one yes or no about the call"
    )]
    fn feed(&mut self, text: &str, settled: bool, ctx: &AreaCtx<'_>) {
        if !self.auto() || (!settled && text.len() < self.turn.fed + 48) {
            return;
        }
        self.turn.fed = text.len();
        let digest = self
            .settings
            .as_ref()
            .is_some_and(|s| s.tts_digest == Some(true));
        if digest && !settled {
            if self.turn.cursor == 0 {
                let (chunks, cursor) = take_chunks(text, 0, 24, false);
                if let Some(first) = chunks.first() {
                    self.turn.cursor = cursor;
                    self.say(first);
                }
            }
            return;
        }
        if digest {
            let rest = text.get(self.turn.cursor..).unwrap_or_default();
            if rest.trim().is_empty() {
                return;
            }
            if text.trim().chars().count() >= DIGEST_MIN_CHARS {
                let run = self.queue.run();
                let tail = rest.to_owned();
                let body = json!({ "text": text }).to_string();
                self.turn.cursor = text.len();
                call(
                    &self.inbox,
                    ctx,
                    EngineCall::post("/api/voice/digest", body),
                    move |v| Msg::Digest(run, tail, v),
                );
                return;
            }
        }
        let min = if self.turn.cursor == 0 { 24 } else { 180 };
        let (chunks, cursor) = take_chunks(text, self.turn.cursor, min, settled);
        self.turn.cursor = cursor;
        for c in chunks {
            self.say(&c);
        }
    }

    /// Feeds the streamed answer to the queue, and its tail once the turn settles.
    fn follow(&mut self, chat: &ChatArea, ctx: &AreaCtx<'_>) {
        let prompt = chat
            .transcript
            .entries()
            .iter()
            .rposition(|e| matches!(e, Entry::User { .. }));
        if prompt != self.prompt {
            self.prompt = prompt;
            self.hush();
        }
        let Some(i) = self.turn.entry.filter(|_| !self.turn.done) else {
            return;
        };
        let settled = !chat.transcript.is_running();
        self.turn.done = settled;
        if let Some(Entry::Assistant(t)) = chat.transcript.entries().get(i) {
            self.feed(t.text(), settled, ctx);
        }
    }

    /// Sends the next span to the engine and starts the next clip.
    fn pump(&mut self, ctx: &AreaCtx<'_>) {
        if let Some((run, text)) = self.queue.next_synth() {
            let body = json!({ "text": text }).to_string();
            call(
                &self.inbox,
                ctx,
                EngineCall::post("/api/tts/speak", body),
                move |v| Msg::Speech(run, v),
            );
        }
        let Some((clip, bytes)) = self.queue.next_clip() else {
            return;
        };
        let (ended, egui) = (Arc::clone(&self.ended), self.egui.clone());
        let done = Box::new(move || {
            ended
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(clip);
            if let Some(egui) = &egui {
                egui.request_repaint();
            }
        });
        match self.audio.play(bytes, done) {
            Ok(playing) => self.queue.started(playing),
            Err(e) => {
                self.hush();
                ctx.toast(
                    ToastOpts::new("Couldn't play the speech", format!("{e}."))
                        .tone(ToastTone::Warn)
                        .timeout(7000.0),
                );
            }
        }
    }

    fn speech_landed(&mut self, run: u64, speech: Option<Speech>, ctx: &AreaCtx<'_>) {
        if !self.queue.current(run) {
            return;
        }
        let clip = speech
            .as_ref()
            .and_then(|s| s.audio_b64.as_deref())
            .and_then(|a| STANDARD.decode(a).ok())
            .filter(|b| !b.is_empty());
        if let Some(clip) = clip {
            self.queue.landed(run, clip);
            return;
        }
        let note = speech.map(|s| s.note).filter(|n| !n.is_empty());
        let manual = self.manual.is_some();
        self.hush();
        if std::mem::replace(&mut self.noted, true) && !manual {
            return;
        }
        let (title, fallback) = if manual {
            (
                "Couldn't read it aloud",
                "Choose a TTS engine in Settings \u{2192} Voice (ElevenLabs, OpenAI, or offline Kokoro).",
            )
        } else {
            (
                "Nothing came back from the speech engine",
                "Pick an engine and voice from the composer's voice button, or add that provider's API key.",
            )
        };
        let action = ToastAction::new("Voice settings");
        self.to_settings = Some(action.clone());
        ctx.toast(
            ToastOpts::new(title, note.as_deref().unwrap_or(fallback))
                .tone(ToastTone::Warn)
                .action(action)
                .action(ToastAction::new("OK"))
                .timeout(7000.0),
        );
    }

    /// Releases the microphone and drops what was heard and not yet written.
    fn drop_mic(&mut self) {
        self.mic.run += 1;
        self.mic.session = None;
        self.mic.pending = 0;
        self.mic.send_after = false;
    }

    /// The mic button and Ctrl+D (`toggleDictation`). `quiet`: conversation mode opened it.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "one yes or no about the call"
    )]
    fn toggle_mic(&mut self, quiet: bool, ctx: &AreaCtx<'_>) {
        if let Some(session) = self.mic.session.take() {
            // A click means "let me read it first": it never sends.
            self.mic.send_after = false;
            if let Some(wav) = session.finish() {
                self.transcribe(&wav, ctx);
            }
            return;
        }
        let (title, desc) = match self.audio.record() {
            Ok(mic) => {
                self.mic.session = Some(Session::new(mic));
                self.mic.warned = false;
                self.mic.send_after = false;
                if !quiet {
                    ctx.toast(
                        ToastOpts::new(
                            "Listening\u{2026}",
                            "Speak naturally - your words land as you pause. It stops on a longer silence, or click the mic to stop.",
                        )
                        .timeout(2800.0),
                    );
                }
                return;
            }
            Err(AudioError::NoDevice) => ("No microphone", "This environment can't capture audio."),
            Err(_) => (
                "Microphone blocked",
                "Allow microphone access to use voice input.",
            ),
        };
        ctx.toast(
            ToastOpts::new(title, desc)
                .tone(ToastTone::Warn)
                .timeout(2800.0),
        );
    }

    fn transcribe(&mut self, wav: &[u8], ctx: &AreaCtx<'_>) {
        self.mic.pending += 1;
        let run = self.mic.run;
        let body = json!({ "audioB64": STANDARD.encode(wav), "mime": "audio/wav" }).to_string();
        call(
            &self.inbox,
            ctx,
            EngineCall::post("/api/transcribe", body),
            move |v| Msg::Heard(run, v),
        );
    }

    fn listen(&mut self, ctx: &AreaCtx<'_>) {
        let Some(session) = &mut self.mic.session else {
            return;
        };
        let heard = session.poll();
        for wav in &heard.clips {
            self.transcribe(wav, ctx);
        }
        if heard.silent {
            self.mic.session = None;
            self.mic.send_after = true;
        } else if let Some(egui) = &self.egui {
            egui.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    fn heard(&mut self, reply: Option<&Transcript>, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        self.mic.pending = self.mic.pending.saturating_sub(1);
        if let Some(t) = reply.filter(|t| !t.text.trim().is_empty()) {
            let text = merge_transcript(chat.composer.text(), &t.text);
            chat.composer.set_text(text);
            return;
        }
        let result = reply.map(|t| SttResult {
            text: &t.text,
            note: t.note.as_deref(),
        });
        let Some(why) = stt_failure_message(result.as_ref()) else {
            return;
        };
        if std::mem::replace(&mut self.mic.warned, true) {
            return;
        }
        // The toast's buttons depend on whether a local server can be started.
        let why = why.to_owned();
        call(
            &self.inbox,
            ctx,
            EngineCall::get("/api/whisper/status"),
            move |v| Msg::Whisper(why, v),
        );
    }

    fn warn_stt(&mut self, why: &str, status: Option<WhisperStatusView>, ctx: &AreaCtx<'_>) {
        let cloud = self
            .settings
            .as_ref()
            .is_some_and(|s| s.stt_provider == SttProvider::Elevenlabs);
        let mut toast = ToastOpts::new("Heard you, but nothing transcribed", why)
            .tone(ToastTone::Warn)
            .timeout(12000.0);
        self.mic.start = status
            .filter(|w| !cloud && !w.running && w.capable && w.bin_available)
            .map(|_| ToastAction::new("Start local Whisper"));
        if let Some(a) = &self.mic.start {
            toast = toast.action(a.clone());
        }
        let settings = ToastAction::new("Voice settings");
        self.mic.settings = Some(settings.clone());
        ctx.toast(toast.action(settings));
    }

    fn toast_presses(&mut self, ctx: &AreaCtx<'_>) {
        let pressed = |a: &Option<ToastAction>| a.as_ref().is_some_and(ToastAction::take_press);
        if pressed(&self.to_settings) || pressed(&self.mic.settings) {
            Self::open_settings(ctx);
        }
        if pressed(&self.mic.start) {
            ctx.toast(
                ToastOpts::new(
                    "Starting local Whisper\u{2026}",
                    "Downloading the model if needed and starting the offline server; dictation keeps listening meanwhile.",
                )
                .timeout(4000.0),
            );
            call(
                &self.inbox,
                ctx,
                EngineCall::post("/api/whisper/start", "{}"),
                Msg::Started,
            );
        }
    }

    fn land(&mut self, msg: Msg, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        match msg {
            Msg::Saved(seq, Some(v)) if seq == self.writes => self.adopt(v),
            // Only the newest read counts, and only if nothing was changed since it was asked.
            Msg::Read(n, seq, Some(v)) if n == self.reads && seq == self.writes => self.adopt(v),
            Msg::Saved(..) | Msg::Read(..) => {}
            Msg::Settings(v) => {
                if v.is_none() {
                    ctx.toast(
                        ToastOpts::new(
                            "Couldn't save the voice setting",
                            "It applies now, but the engine didn't answer, so it may not survive a restart.",
                        )
                        .tone(ToastTone::Warn)
                        .timeout(4500.0),
                    );
                }
            }
            Msg::Voices(n, data) => {
                if n == self.pop.asked {
                    self.pop.loading = false;
                    self.pop.data = data;
                }
            }
            Msg::Speech(run, speech) => self.speech_landed(run, speech, ctx),
            Msg::Digest(run, tail, v) => {
                if self.queue.current(run) {
                    let digest = v.map(|d| d.digest).unwrap_or_default();
                    if digest.trim().is_empty() {
                        for c in take_chunks(&tail, 0, 180, true).0 {
                            self.say(&c);
                        }
                    } else {
                        self.say(&digest);
                    }
                }
            }
            Msg::Heard(run, reply) => {
                if run == self.mic.run {
                    self.heard(reply.as_ref(), chat, ctx);
                }
            }
            Msg::Whisper(why, status) => self.warn_stt(&why, status, ctx),
            Msg::Started(r) => {
                let toast = match r {
                    Some(a) if a.ok => {
                        self.mic.warned = false;
                        ToastOpts::new(
                            "Local Whisper is running",
                            "Speak again - your words will land in the prompt bar.",
                        )
                        .timeout(4000.0)
                    }
                    other => ToastOpts::new(
                        "Couldn't start local Whisper",
                        other
                            .and_then(|a| a.reason)
                            .unwrap_or_else(|| "See Settings \u{2192} Voice.".to_owned()),
                    )
                    .tone(ToastTone::Warn)
                    .timeout(5000.0),
                };
                ctx.toast(toast);
            }
        }
    }
}

/// The two flags as they go together: conversation mode needs auto-speak, and goes off with it.
fn coupled(auto: Option<bool>, conversation: Option<bool>) -> (Option<bool>, Option<bool>) {
    match (auto, conversation) {
        (_, Some(true)) => (Some(true), Some(true)),
        (Some(false), _) => (Some(false), Some(false)),
        other => other,
    }
}

/// The wire id of an engine; `None` for one this client does not know.
fn provider_id(p: TtsProvider) -> Option<String> {
    serde_json::to_value(p)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
}

impl ChatPart for Part {
    fn set_audio(&mut self, audio: &Rc<dyn Audio>) {
        self.audio = Rc::clone(audio);
    }

    /// A new turn silences the last one.
    fn on_turn_event(&mut self, chat: &mut ChatArea, _: &ChatEvent, ctx: &AreaCtx<'_>, _: f64) {
        let t = &chat.transcript;
        let answer = t.live_index().or_else(|| {
            t.entries()
                .iter()
                .rposition(|e| matches!(e, Entry::Assistant(_)))
        });
        if answer.is_some() && answer != self.turn.entry {
            self.noted = false;
            self.turn = Turn {
                entry: answer,
                ..Turn::default()
            };
            self.load_settings(ctx);
        }
    }

    fn on_shell_event(&mut self, _: &mut ChatArea, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if event.get::<VoiceSettingsSaved>().is_some() {
            self.load_settings(ctx);
        }
        if let Some(f) = event.get::<VoiceFlagsSet>() {
            self.set_flags(f.auto, f.conversation);
        }
    }

    fn on_reset(&mut self, _: &mut ChatArea) {
        self.hush();
        self.drop_mic();
        self.turn = Turn::default();
    }

    fn background(&mut self, chat: &mut ChatArea, ctx: &AreaCtx<'_>) {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for m in msgs {
            self.land(m, chat, ctx);
        }
        self.toast_presses(ctx);
        if let Some((i, text)) = self.clicked.take() {
            self.read_aloud(i, &text);
        }
        self.follow(chat, ctx);
        self.listen(ctx);
        let ended = std::mem::take(&mut *self.ended.lock().unwrap_or_else(PoisonError::into_inner));
        for clip in ended {
            if self.queue.ended(clip) {
                let manual = self.manual.take().is_some();
                // Conversation mode: the agent stopped talking by itself, so the mic opens.
                if !manual
                    && self.conversation()
                    && !chat.transcript.is_running()
                    && self.mic.session.is_none()
                    && self.egui.as_ref().is_none_or(|c| c.input(|i| i.focused))
                {
                    self.toggle_mic(true, ctx);
                }
            }
        }
        self.pump(ctx);
        // Conversation mode: a session that ended on silence sends once its words have landed.
        if self.mic.send_after && self.mic.pending == 0 {
            self.mic.send_after = false;
            if self.conversation() && !chat.transcript.is_running() {
                chat.send_composer(ctx, ctx.time());
            }
        }
    }

    fn composer_ui(&mut self, chat: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.egui.get_or_insert_with(|| ui.ctx().clone());
        if !self.asked {
            self.load_settings(ctx);
        }
        let field = chat.composer.field_id();
        if ui.memory(|m| m.has_focus(field))
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::D))
        {
            self.toggle_mic(false, ctx);
        }
    }

    fn input_tools_ui(&mut self, _: &mut ChatArea, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        self.mic_button(ui, ctx);
        self.voice_chip(ui, ctx);
    }

    fn tools_ui(&mut self, _: &mut ChatArea, ui: &mut Ui, _: &AreaCtx<'_>) {
        self.speaking_strip(ui);
    }

    fn reply_action_ui(&mut self, ui: &mut Ui, i: usize, turn: &AssistantTurn, row: Rect) -> f32 {
        self.read_button(ui, i, turn, row)
    }
}
