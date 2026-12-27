// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Voice on the main composer: Read aloud, auto-speak, the voice chip and popover, dictation and
//! conversation mode. Real clicks and keys against a scripted engine and a scripted sound card.

#![expect(
    clippy::fn_params_excessive_bools,
    reason = "the two read-aloud flags, as the settings carry them"
)]

mod chat_fake;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chat_fake::stream_over;
use egui::accesskit::Role;
use egui::{Key, Modifiers, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_audio::{Audio, AudioError, Done, Playing, Recording};
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::chat::voice::{VoiceFlagsSet, VoiceSettingsSaved};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Method, Requests,
    ShellEvent, StreamCall,
};
use lucid_ui_kit::widgets::ToastOpts;

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);

/// What the sound card was asked for and holds open.
#[derive(Default)]
struct Card {
    played: Vec<Vec<u8>>,
    ends: Vec<Done>,
    open_clips: usize,
    mics_opened: usize,
    open_mics: usize,
    heard: Vec<f32>,
    refuse: Option<AudioError>,
}

#[derive(Clone, Default)]
struct FakeAudio(Rc<RefCell<Card>>);

impl fmt::Debug for FakeAudio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FakeAudio")
    }
}

#[derive(Debug)]
struct Clip(FakeAudio);

impl Playing for Clip {}

impl Drop for Clip {
    fn drop(&mut self) {
        self.0.0.borrow_mut().open_clips -= 1;
    }
}

#[derive(Debug)]
struct Mic(FakeAudio);

impl Recording for Mic {
    fn take(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.0.0.borrow_mut().heard)
    }

    fn rate(&self) -> u32 {
        16_000
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.0.0.borrow_mut().open_mics -= 1;
    }
}

impl Audio for FakeAudio {
    fn play(&self, clip: Vec<u8>, done: Done) -> Result<Box<dyn Playing>, AudioError> {
        let mut c = self.0.borrow_mut();
        c.played.push(clip);
        c.ends.push(done);
        c.open_clips += 1;
        Ok(Box::new(Clip(self.clone())))
    }

    fn record(&self) -> Result<Box<dyn Recording>, AudioError> {
        let mut c = self.0.borrow_mut();
        if let Some(e) = c.refuse.clone() {
            return Err(e);
        }
        c.mics_opened += 1;
        c.open_mics += 1;
        Ok(Box::new(Mic(self.clone())))
    }
}

impl FakeAudio {
    /// `seconds` of sound at `level` reach the microphone.
    fn hear(&self, level: f32, seconds: usize) {
        self.0
            .borrow_mut()
            .heard
            .extend(std::iter::repeat_n(level, 16_000 * seconds));
    }
}

/// The replies still to give per key.
type Queues = Vec<(String, VecDeque<Result<String, String>>)>;

/// Scripted replies per `METHOD path`; a call with none is held until the test answers it.
#[derive(Default, Clone)]
struct Script {
    calls: Arc<Mutex<Vec<EngineCall>>>,
    replies: Arc<Mutex<Queues>>,
    held: Arc<Mutex<Vec<(String, EngineReply)>>>,
}

impl fmt::Debug for Script {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Script")
    }
}

fn key(call: &EngineCall) -> String {
    let method = if call.method == Method::Get {
        "GET"
    } else {
        "POST"
    };
    format!("{method} {}", call.path)
}

fn answer(reply: EngineReply, r: Result<String, String>) {
    reply(r.map_err(EngineError::Failed));
}

impl Script {
    fn on(self, key: &str, r: Result<&str, &str>) -> Self {
        let r = r.map(str::to_owned).map_err(str::to_owned);
        {
            let mut all = self.replies.lock().expect("lock");
            match all.iter_mut().find(|(k, _)| k == key) {
                Some((_, q)) => q.push_back(r),
                None => all.push((key.to_owned(), VecDeque::from([r]))),
            }
        }
        self
    }

    fn release(&self, key: &str, r: Result<&str, &str>) {
        let reply = {
            let mut held = self.held.lock().expect("lock");
            let i = held
                .iter()
                .position(|(k, _)| k == key)
                .unwrap_or_else(|| panic!("no held call: {key}"));
            held.remove(i).1
        };
        answer(reply, r.map(str::to_owned).map_err(str::to_owned));
    }

    /// Answers the newest held call of `key`.
    fn release_newest(&self, key: &str, r: Result<&str, &str>) {
        let reply = {
            let mut held = self.held.lock().expect("lock");
            let i = held
                .iter()
                .rposition(|(k, _)| k == key)
                .unwrap_or_else(|| panic!("no held call: {key}"));
            held.remove(i).1
        };
        answer(reply, r.map(str::to_owned).map_err(str::to_owned));
    }

    fn bodies(&self, k: &str) -> Vec<String> {
        self.calls
            .lock()
            .expect("lock")
            .iter()
            .filter(|c| key(c) == k)
            .map(|c| c.body.clone().unwrap_or_default())
            .collect()
    }
}

impl Engine for Script {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        let k = key(&call);
        self.calls.lock().expect("lock").push(call);
        let next = self
            .replies
            .lock()
            .expect("lock")
            .iter_mut()
            .find(|(key, _)| *key == k)
            .and_then(|(_, q)| q.pop_front());
        match next {
            Some(r) => answer(reply, r),
            None => self.held.lock().expect("lock").push((k, reply)),
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        stream_over(self, call)
    }
}

struct State {
    area: ChatArea,
    requests: Requests,
    engine: Script,
}

fn start(engine: Script, audio: &FakeAudio) -> Harness<'static, State> {
    let mut area = ChatArea::default();
    let card: Rc<dyn Audio> = Rc::new(audio.clone());
    area.set_audio(&card);
    let state = State {
        area,
        requests: Requests::default(),
        engine,
    };
    let mut h = Harness::builder()
        .with_size(WIDE)
        .with_step_dt(0.05)
        .build_ui_state(
            |ui, s: &mut State| {
                let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
                s.area.background(&ctx);
                s.area.composer_ui(ui, &ctx);
                // The thread has its own column below, as in the shell: it must not cover the bar.
                let mut rest = ui.available_rect_before_wrap();
                rest.min.y += 16.0;
                ui.scope_builder(egui::UiBuilder::new().max_rect(rest), |ui| {
                    s.area.ui(ui, &ctx);
                });
            },
            state,
        );
    steps(&mut h);
    h
}

/// A few frames; a recording or speaking area never settles, so `run` is not used.
fn steps(h: &mut Harness<'static, State>) {
    for _ in 0..4 {
        h.step();
    }
}

fn settings(auto: bool, conversation: bool) -> String {
    format!(
        r#"{{"ok":true,"data":{{"sttProvider":"whisper","sttUrl":"","ttsProvider":"local-tts","ttsVoice":"v1","ttsVoiceFavorites":[],"ttsAutoSpeak":{auto},"ttsConversation":{conversation}}}}}"#
    )
}

/// An engine that has these settings for every time they are asked.
fn engine(auto: bool, conversation: bool) -> Script {
    let mut e = Script::default();
    for _ in 0..8 {
        e = e.on("GET /api/voice-settings", Ok(&settings(auto, conversation)));
    }
    e
}

const TURN: &str = concat!(
    r#"{"type":"token","text":"The answer is four, as **expected**."}"#,
    "\n",
    r#"{"type":"done"}"#,
    "\n"
);
/// `audio` is base64 of `abc`.
const AUDIO: &str = r#"{"ok":true,"data":{"audioB64":"YWJj","mime":"audio/wav","note":""}}"#;

fn click(h: &mut Harness<'static, State>, label: &str) {
    h.get_by_label(label).click();
    steps(h);
}

fn send(h: &mut Harness<'static, State>, prompt: &str) {
    h.get_by_role(Role::MultilineTextInput).focus();
    steps(h);
    h.get_by_role(Role::MultilineTextInput).type_text(prompt);
    steps(h);
    h.key_press(Key::Enter);
    steps(h);
}

fn composer(h: &Harness<'static, State>) -> String {
    h.get_by_role(Role::MultilineTextInput)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

fn titles(h: &Harness<'static, State>) -> Vec<String> {
    let toasts: Vec<ToastOpts> = h.state().requests.take_toasts();
    toasts.iter().map(|t| format!("{t:?}")).collect()
}

fn toasted(h: &Harness<'static, State>, text: &str) -> bool {
    titles(h).iter().any(|t| t.contains(text))
}

/// The mic button's name, with this platform's shortcut.
const MIC: &str = if cfg!(target_os = "macos") {
    "Dictate \u{b7} Cmd+D"
} else {
    "Dictate \u{b7} Ctrl+D"
};

#[test]
fn nothing_is_opened_until_the_user_asks() {
    let audio = FakeAudio::default();
    let h = start(engine(false, false), &audio);
    let card = audio.0.borrow();
    assert_eq!((card.mics_opened, card.played.len()), (0, 0));
    drop(h);
}

#[test]
fn read_aloud_on_a_reply_speaks_it_and_stops() {
    // APPA-208, APPC-326, APPC-327, CHAT-077, CHAT-078
    let audio = FakeAudio::default();
    let e = engine(false, false).on("POST /api/chat", Ok(TURN));
    let mut h = start(e.clone(), &audio);
    send(&mut h, "How much?");
    assert!(
        e.bodies("POST /api/tts/speak").is_empty(),
        "auto-speak is off"
    );
    click(&mut h, "Read aloud");
    let asked = e.bodies("POST /api/tts/speak");
    assert_eq!(asked, [r#"{"text":"The answer is four, as expected."}"#]);
    assert!(h.query_by_label("Synthesizing").is_some());
    e.release("POST /api/tts/speak", Ok(AUDIO));
    steps(&mut h);
    assert_eq!(audio.0.borrow().played, [b"abc".to_vec()]);
    assert!(h.query_by_label("Speaking").is_some());
    click(&mut h, "Stop reading aloud");
    assert_eq!(audio.0.borrow().open_clips, 0, "the device is released");
    assert!(h.query_by_label("Speaking").is_none());
}

#[test]
fn auto_speak_reads_a_reply_and_a_new_turn_silences_it() {
    // CHAT-076, CHAT-078, APPA-353
    let audio = FakeAudio::default();
    let e = engine(true, false)
        .on("POST /api/chat", Ok(TURN))
        .on("POST /api/tts/speak", Ok(AUDIO));
    let mut h = start(e, &audio);
    send(&mut h, "How much?");
    assert_eq!(audio.0.borrow().open_clips, 1);
    send(&mut h, "And now?");
    assert_eq!(audio.0.borrow().open_clips, 0, "stopped at the new turn");
}

#[test]
fn a_speech_engine_with_no_audio_says_so_once() {
    // CHAT-079
    let audio = FakeAudio::default();
    let e = engine(true, false).on("POST /api/chat", Ok(TURN)).on(
        "POST /api/tts/speak",
        Ok(r#"{"ok":true,"data":{"audioB64":null,"mime":"","note":"no key"}}"#),
    );
    let mut h = start(e, &audio);
    send(&mut h, "How much?");
    let got = titles(&h);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        got[0].contains("Nothing came back from the speech engine") && got[0].contains("no key")
    );
    assert_eq!(audio.0.borrow().played.len(), 0);
}

#[test]
fn the_voice_chip_opens_the_engines_and_voices_and_saves_the_picks() {
    // APPA-101, APPC-341, APPC-343, APPC-345, APPC-348, CHAT-081
    let voices = r#"{"ok":true,"data":{"provider":"local-tts","engines":[
        {"id":"local-tts","label":"Local","blurb":"on this machine","cloud":false,"liveList":true,"ready":true,"reason":""},
        {"id":"openai-tts","label":"OpenAI","blurb":"cloud","cloud":true,"liveList":false,"ready":false,"reason":"Add a key."}],
        "voices":[{"voiceId":"v1","name":"Nova"},{"voiceId":"v2","name":"Onyx"}],
        "favorites":[],"selected":"v1","autoSpeak":false,"conversation":false}}"#;
    let audio = FakeAudio::default();
    let e = engine(false, false).on("GET /api/voices?provider=local-tts", Ok(voices));
    let mut h = start(e.clone(), &audio);
    click(&mut h, "Voice - read aloud");
    click(&mut h, "OpenAI  \u{b7}  needs setup");
    assert!(toasted(&h, "OpenAI isn't ready"), "it says why");
    click(&mut h, "Onyx");
    click(&mut h, "Speak replies as they stream");
    let saved = e.bodies("POST /api/voice-settings");
    assert_eq!(
        saved,
        [
            r#"{"ttsVoice":"v2"}"#,
            r#"{"ttsAutoSpeak":true,"ttsReadAloudChosen":true}"#
        ]
    );
    e.release("POST /api/voice-settings", Err("engine gone"));
    e.release("POST /api/voice-settings", Err("engine gone"));
    steps(&mut h);
    assert!(toasted(&h, "Couldn't save the voice setting"));
    click(&mut h, "Test voice");
    assert_eq!(e.bodies("POST /api/tts/speak").len(), 1);
}

#[test]
fn dictation_writes_each_utterance_and_stops_after_silence() {
    // CHAT-060, CHAT-064, CHAT-065, CHAT-067, CHAT-068, APPC-358
    let audio = FakeAudio::default();
    let e = engine(false, false);
    let mut h = start(e.clone(), &audio);
    click(&mut h, MIC);
    assert!(toasted(&h, "Listening"));
    assert_eq!(audio.0.borrow().open_mics, 1);
    audio.hear(0.3, 1);
    audio.hear(0.0, 1);
    steps(&mut h);
    let sent = e.bodies("POST /api/transcribe");
    assert_eq!(sent.len(), 1, "one clip after the pause");
    assert!(sent[0].contains(r#""mime":"audio/wav""#) && sent[0].contains("UklGR"));
    assert!(h.query_by_label("0:02").is_some(), "the clock runs");
    e.release(
        "POST /api/transcribe",
        Ok(r#"{"ok":true,"data":{"text":" open the log "}}"#),
    );
    steps(&mut h);
    assert_eq!(composer(&h), "open the log");
    audio.hear(0.0, 3);
    steps(&mut h);
    assert_eq!(
        audio.0.borrow().open_mics,
        0,
        "silence released the microphone"
    );
    assert_eq!(
        e.bodies("POST /api/transcribe").len(),
        1,
        "silence is not sent"
    );
    assert!(e.bodies("POST /api/chat").is_empty(), "nothing is sent");
}

#[test]
fn ctrl_d_starts_and_a_click_stops_and_never_sends() {
    // CHAT-061, CHAT-062
    let audio = FakeAudio::default();
    let e = engine(true, true);
    let mut h = start(e.clone(), &audio);
    h.get_by_role(Role::MultilineTextInput).focus();
    steps(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::D);
    steps(&mut h);
    assert_eq!(audio.0.borrow().open_mics, 1);
    audio.hear(0.3, 1);
    steps(&mut h);
    click(&mut h, MIC);
    assert_eq!(audio.0.borrow().open_mics, 0);
    e.release(
        "POST /api/transcribe",
        Ok(r#"{"ok":true,"data":{"text":"wait"}}"#),
    );
    steps(&mut h);
    assert_eq!(composer(&h), "wait");
    assert_eq!(e.bodies("POST /api/chat").len(), 0);
}

#[test]
fn conversation_mode_sends_after_silence_and_listens_after_the_reply() {
    // CHAT-075, CHAT-080
    let audio = FakeAudio::default();
    let e = engine(true, true)
        .on(
            "POST /api/transcribe",
            Ok(r#"{"ok":true,"data":{"text":"how much"}}"#),
        )
        .on("POST /api/chat", Ok(TURN))
        .on("POST /api/tts/speak", Ok(AUDIO));
    let mut h = start(e.clone(), &audio);
    click(&mut h, MIC);
    audio.hear(0.3, 1);
    audio.hear(0.0, 4);
    steps(&mut h);
    assert_eq!(e.bodies("POST /api/chat"), [r#"{"text":"how much"}"#]);
    assert_eq!(audio.0.borrow().open_mics, 0);
    let end = audio.0.borrow_mut().ends.pop().expect("a clip plays");
    end();
    steps(&mut h);
    assert_eq!(audio.0.borrow().open_mics, 1, "the mic opens by itself");
    assert_eq!(audio.0.borrow().open_clips, 0);
}

/// The shell tells the conversation `event`.
fn tell(h: &mut Harness<'static, State>, event: &ShellEvent) {
    let s = h.state_mut();
    let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
    s.area.on_event(event, &ctx);
    steps(h);
}

#[test]
fn conversation_mode_holds_the_send_while_main_switches_sessions() {
    let audio = FakeAudio::default();
    let e = engine(true, true).on(
        "POST /api/transcribe",
        Ok(r#"{"ok":true,"data":{"text":"how much"}}"#),
    );
    let mut h = start(e.clone(), &audio);
    click(&mut h, MIC);
    tell(&mut h, &ShellEvent::SessionSwitching);
    let _ = titles(&h);
    audio.hear(0.3, 1);
    audio.hear(0.0, 4);
    steps(&mut h);
    assert!(e.bodies("POST /api/chat").is_empty(), "nothing went out");
    assert_eq!(composer(&h), "how much", "the words stay");
    assert!(toasted(&h, "Checking connection"));
}

#[test]
fn conversation_mode_switched_off_in_settings_stops_the_open_mic_sending() {
    let audio = FakeAudio::default();
    let mut e = Script::default().on("GET /api/voice-settings", Ok(&settings(true, true)));
    for _ in 0..8 {
        e = e.on("GET /api/voice-settings", Ok(&settings(true, false)));
    }
    let e = e.on(
        "POST /api/transcribe",
        Ok(r#"{"ok":true,"data":{"text":"how much"}}"#),
    );
    let mut h = start(e.clone(), &audio);
    click(&mut h, MIC);
    tell(&mut h, &ShellEvent::of(VoiceSettingsSaved));
    assert_eq!(audio.0.borrow().open_mics, 0, "released, no pause needed");
    click(&mut h, MIC);
    audio.hear(0.3, 1);
    audio.hear(0.0, 4);
    steps(&mut h);
    assert_eq!(audio.0.borrow().open_mics, 0, "the silence ended it");
    assert!(e.bodies("POST /api/chat").is_empty(), "nothing went out");
    assert_eq!(composer(&h), "how much");
}

#[test]
fn a_conversation_switch_pressed_in_settings_releases_the_mic_before_its_save() {
    let audio = FakeAudio::default();
    // The engine still says "on": the save is not through, or it failed.
    let e = engine(true, true).on(
        "POST /api/transcribe",
        Ok(r#"{"ok":true,"data":{"text":"how much"}}"#),
    );
    let mut h = start(e.clone(), &audio);
    click(&mut h, MIC);
    assert_eq!(audio.0.borrow().open_mics, 1);
    let off = VoiceFlagsSet {
        auto: None,
        conversation: Some(false),
    };
    tell(&mut h, &ShellEvent::of(off));
    assert_eq!(audio.0.borrow().open_mics, 0, "released at the press");
    click(&mut h, MIC);
    audio.hear(0.3, 1);
    audio.hear(0.0, 4);
    steps(&mut h);
    assert!(
        e.bodies("POST /api/chat").is_empty(),
        "a pause sends nothing"
    );
    assert_eq!(composer(&h), "how much");
}

#[test]
fn an_older_settings_read_that_lands_last_changes_nothing() {
    let audio = FakeAudio::default();
    let get = "GET /api/voice-settings";
    let e = Script::default().on(get, Ok(&settings(true, true))).on(
        "POST /api/transcribe",
        Ok(r#"{"ok":true,"data":{"text":"how much"}}"#),
    );
    let mut h = start(e.clone(), &audio);
    tell(&mut h, &ShellEvent::of(VoiceSettingsSaved));
    tell(&mut h, &ShellEvent::of(VoiceSettingsSaved));
    e.release_newest(get, Ok(&settings(true, false)));
    steps(&mut h);
    e.release(get, Ok(&settings(true, true)));
    steps(&mut h);
    click(&mut h, MIC);
    audio.hear(0.3, 1);
    audio.hear(0.0, 4);
    steps(&mut h);
    assert!(e.bodies("POST /api/chat").is_empty(), "conversation is off");
    assert_eq!(composer(&h), "how much");
}

#[test]
fn a_refused_or_missing_microphone_says_so() {
    // CHAT-069, CHAT-070
    for (error, title) in [
        (AudioError::NoDevice, "No microphone"),
        (AudioError::Blocked("denied".into()), "Microphone blocked"),
    ] {
        let audio = FakeAudio::default();
        audio.0.borrow_mut().refuse = Some(error);
        let mut h = start(engine(false, false), &audio);
        click(&mut h, MIC);
        assert!(toasted(&h, title), "{title}");
    }
}

#[test]
fn a_dead_transcriber_offers_to_start_local_whisper() {
    // CHAT-071, CHAT-072, CHAT-073, CHAT-074
    let status = r#"{"ok":true,"data":{"capable":true,"summary":"","binAvailable":true,"binHint":"",
        "running":false,"port":9111,"tiers":[],"install":{"active":false,"fraction":0,"phase":"idle"}}}"#;
    let audio = FakeAudio::default();
    let e = engine(false, false)
        .on("POST /api/transcribe", Err("refused"))
        .on("GET /api/whisper/status", Ok(status));
    let mut h = start(e, &audio);
    click(&mut h, MIC);
    let _ = titles(&h);
    audio.hear(0.3, 1);
    audio.hear(0.0, 1);
    steps(&mut h);
    let toasts: Vec<ToastOpts> = h.state().requests.take_toasts();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    let shown = format!("{:?}", toasts[0]);
    assert!(
        shown.contains("Heard you, but nothing transcribed"),
        "{shown}"
    );
    assert!(shown.contains("Start local Whisper") && shown.contains("Voice settings"));
}
