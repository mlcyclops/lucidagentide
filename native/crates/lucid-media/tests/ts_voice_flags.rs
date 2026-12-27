// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/voice_flags.test.ts` (7 tests) plus `char_` tests.
//! The last three TS tests drive `settings_store.ts` (not ported). They are ported against a minimal in-test
//! store that mirrors exactly what `settings_store.setVoiceSettings` / `voiceSettings` do with the read-aloud
//! flags (see `PORTING.d/voice_flags.md`), so they still pin the `voice_flags` rule the store applies.
use lucid_media::voice_flags::*;
use serde_json::{Map, Value, json};

const OFF: ReadAloudFlags = ReadAloudFlags {
    tts_auto_speak: false,
    tts_conversation: false,
    tts_digest: false,
};
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "test helper mirrors the TS flags object"
)]
fn f(a: bool, c: bool, d: bool) -> ReadAloudFlags {
    ReadAloudFlags {
        tts_auto_speak: a,
        tts_conversation: c,
        tts_digest: d,
    }
}
fn p(a: Option<bool>, c: Option<bool>, d: Option<bool>) -> ReadAloudPatch {
    ReadAloudPatch {
        tts_auto_speak: a,
        tts_conversation: c,
        tts_digest: d,
    }
}

/// Mirror of the stored file's read-aloud keys plus ttsReadAloudChosen.
#[derive(Default)]
struct Store {
    stored: ReadAloudPatch,
    chosen: bool,
}
impl Store {
    fn set(&mut self, patch: Value) -> ReadAloudFlags {
        let obj: Map<String, Value> = patch.as_object().cloned().expect("patch is an object");
        if touches_read_aloud(&obj) {
            let rp: ReadAloudPatch = serde_json::from_value(patch).expect("read-aloud patch");
            let next = apply_read_aloud_patch(effective_read_aloud(&self.stored), &rp);
            self.stored = p(
                Some(next.tts_auto_speak),
                Some(next.tts_conversation),
                Some(next.tts_digest),
            );
        }
        if obj.get("ttsReadAloudChosen") == Some(&Value::Bool(true)) {
            self.chosen = true;
        }
        self.view()
    }
    fn view(&self) -> ReadAloudFlags {
        let e = effective_read_aloud(&self.stored);
        ReadAloudFlags {
            tts_digest: e.tts_digest && e.tts_auto_speak,
            ..e
        }
    }
}

#[test]
fn ts_voice_flags_auto_speak_off_turns_conversation_off_and_turning_auto_speak_back_on_does_not_revive_it()
 {
    let talking = apply_read_aloud_patch(OFF, &p(None, Some(true), None));
    assert_eq!(talking, f(true, true, false));
    let off = apply_read_aloud_patch(talking, &p(Some(false), None, None));
    assert!(!off.tts_conversation);
    assert!(!apply_read_aloud_patch(off, &p(Some(true), None, None)).tts_conversation);
}

#[test]
fn ts_voice_flags_off_wins_inside_one_patch_and_the_same_click_twice_lands_on_the_same_flags() {
    assert_eq!(
        apply_read_aloud_patch(OFF, &p(Some(false), Some(true), None)),
        OFF
    );
    let once = apply_read_aloud_patch(f(true, true, true), &p(None, Some(false), None));
    assert_eq!(
        apply_read_aloud_patch(once, &p(None, Some(false), None)),
        once
    );
    assert_eq!(once, f(true, false, true));
}

#[test]
fn ts_voice_flags_digest_is_a_preference_about_how_to_speak_it_survives_auto_speak_off() {
    assert!(apply_read_aloud_patch(f(true, false, true), &p(Some(false), None, None)).tts_digest);
}

#[test]
fn ts_voice_flags_a_stored_conversation_under_auto_speak_off_reads_as_off_older_settings_files() {
    assert!(!effective_read_aloud(&p(Some(false), Some(true), None)).tts_conversation);
}

#[test]
fn ts_voice_flags_off_then_on_again_conversation_stays_off_in_the_view_and_on_disk() {
    let mut s = Store::default();
    s.set(json!({ "ttsConversation": true }));
    let v = s.view();
    assert!(v.tts_auto_speak && v.tts_conversation);
    s.set(json!({ "ttsAutoSpeak": false }));
    assert_eq!(s.stored.tts_conversation, Some(false));
    assert!(!s.set(json!({ "ttsAutoSpeak": true })).tts_conversation);
}

#[test]
fn ts_voice_flags_a_legacy_file_storing_conversation_under_auto_speak_off_does_not_bring_it_back() {
    let mut s = Store {
        stored: p(Some(false), Some(true), None),
        chosen: false,
    };
    assert!(!s.set(json!({ "ttsAutoSpeak": true })).tts_conversation);
}

#[test]
fn ts_voice_flags_a_user_click_is_remembered_so_the_agent_stage_leaves_the_flags_alone() {
    let mut s = Store::default();
    assert!(!s.chosen);
    s.set(json!({ "ttsAutoSpeak": false, "ttsReadAloudChosen": true }));
    assert!(s.chosen);
    s.set(json!({ "ttsReadAloudChosen": false }));
    assert!(s.chosen);
}

#[test]
fn char_voice_flags_effective_defaults_and_digest_independent() {
    assert_eq!(effective_read_aloud(&ReadAloudPatch::default()), OFF);
    assert_eq!(
        effective_read_aloud(&p(None, Some(true), Some(true))),
        f(false, false, true)
    );
    assert_eq!(
        effective_read_aloud(&p(Some(true), Some(true), Some(false))),
        f(true, true, false)
    );
}

#[test]
fn char_voice_flags_empty_patch_normalizes_conversation_without_auto() {
    assert_eq!(
        apply_read_aloud_patch(f(false, true, false), &ReadAloudPatch::default()),
        f(false, false, false)
    );
    assert_eq!(
        apply_read_aloud_patch(f(true, false, false), &p(None, None, Some(true))),
        f(true, false, true)
    );
}

#[test]
fn char_voice_flags_touches_read_aloud_checks_key_presence_only() {
    let m = |v: Value| v.as_object().cloned().unwrap();
    assert!(!touches_read_aloud(&Map::new()));
    assert!(!touches_read_aloud(&m(
        json!({ "ttsVoice": "x", "ttsReadAloudChosen": true })
    )));
    assert!(touches_read_aloud(&m(json!({ "ttsDigest": null }))));
    assert!(touches_read_aloud(&m(json!({ "ttsConversation": false }))));
    assert!(touches_read_aloud(&m(json!({ "ttsAutoSpeak": 1 }))));
}

#[test]
fn char_voice_flags_null_patch_turns_the_flag_off() {
    let p: ReadAloudPatch = serde_json::from_str(r#"{"ttsAutoSpeak": null}"#).unwrap();
    assert_eq!(p.tts_auto_speak, Some(false));
    let on = ReadAloudFlags {
        tts_auto_speak: true,
        tts_conversation: true,
        tts_digest: false,
    };
    let r = apply_read_aloud_patch(on, &p);
    assert!(!r.tts_auto_speak && !r.tts_conversation);
    let absent: ReadAloudPatch = serde_json::from_str("{}").unwrap();
    assert_eq!(absent.tts_auto_speak, None);
}
