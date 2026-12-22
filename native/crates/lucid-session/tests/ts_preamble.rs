//! Tests ported from the TS `preamble` suite.
use lucid_session::preamble::*;

const PERSONA: &str = "UNTRUSTED_CONTENT_START\n[persona]\nBe terse.\nUNTRUSTED_CONTENT_END";
const SKILL: &str = "<active-skill name=\"reviewer\">\nReview carefully.\n</active-skill>";
const PROFILE: &str = "<user-profile note=\"learned\">\nLikes caramel custard.\n</user-profile>";
const MEMORY: &str =
    "<recalled-memory>\n- (trusted) build-system: builds with Bun.\n</recalled-memory>";

#[expect(
    clippy::unnecessary_wraps,
    reason = "fills Option<String> fields of PreambleState"
)]
fn s(x: &str) -> Option<String> {
    Some(x.to_string())
}

#[test]
fn ts_preamble_empty_state_empty_preamble() {
    let r = build_user_turn_preamble(&PreambleState::default());
    assert_eq!(r.preamble, "");
    assert!(!r.memory_recall_delivered);
}

#[test]
fn ts_preamble_persona_skill_profile_are_all_included_on_a_turn() {
    let r = build_user_turn_preamble(&PreambleState {
        persona: s(PERSONA),
        skill: s(SKILL),
        profile: PROFILE.into(),
        ..Default::default()
    });
    assert!(r.preamble.contains("Be terse."));
    assert!(r.preamble.contains("active-skill"));
    assert!(r.preamble.contains("Likes caramel custard."));
}

#[test]
fn ts_preamble_persona_skill_profile_persist_across_turns_issue_54() {
    let state = PreambleState {
        persona: s(PERSONA),
        skill: s(SKILL),
        profile: PROFILE.into(),
        memory_recall: s(MEMORY),
        ..Default::default()
    };
    let t1 = build_user_turn_preamble(&state);
    for k in [
        "Be terse.",
        "active-skill",
        "Likes caramel custard.",
        "recalled-memory",
    ] {
        assert!(t1.preamble.contains(k), "{k}");
    }
    let t2 = build_user_turn_preamble(&PreambleState {
        memory_recall_delivered: t1.memory_recall_delivered,
        ..state
    });
    for k in ["Be terse.", "active-skill", "Likes caramel custard."] {
        assert!(t2.preamble.contains(k), "{k}");
    }
    assert!(!t2.preamble.contains("recalled-memory"));
}

#[test]
fn ts_preamble_cross_session_memory_recall_is_delivered_exactly_once_and_flips_the_flag() {
    let first = build_user_turn_preamble(&PreambleState {
        memory_recall: s(MEMORY),
        ..Default::default()
    });
    assert!(first.preamble.contains("recalled-memory"));
    assert!(first.memory_recall_delivered);
    let second = build_user_turn_preamble(&PreambleState {
        memory_recall: s(MEMORY),
        memory_recall_delivered: true,
        ..Default::default()
    });
    assert_eq!(second.preamble, "");
}

#[test]
fn ts_preamble_the_live_profile_reflects_the_latest_value_each_turn() {
    let t1 = build_user_turn_preamble(&PreambleState {
        profile: "<user-profile note=\"learned\">\nA\n</user-profile>".into(),
        ..Default::default()
    });
    assert!(t1.preamble.contains('A'));
    let t2 = build_user_turn_preamble(&PreambleState {
        profile: "<user-profile note=\"learned\">\nA\nB\n</user-profile>".into(),
        ..Default::default()
    });
    assert!(t2.preamble.contains('B'));
}

#[test]
fn ts_preamble_p_voice_5_the_spoken_reply_block_is_standing_and_vanishes_with_the_mode() {
    let spoken = "<spoken-reply mode=\"conversation\">\nWrite for the ear.\n</spoken-reply>";
    let on = PreambleState {
        spoken_reply: s(spoken),
        persona: s(PERSONA),
        skill: s(SKILL),
        ..Default::default()
    };
    let t1 = build_user_turn_preamble(&on);
    assert!(t1.preamble.contains("spoken-reply"));
    let again = build_user_turn_preamble(&PreambleState {
        memory_recall_delivered: t1.memory_recall_delivered,
        ..on
    });
    assert!(again.preamble.contains("spoken-reply"));
    let off = build_user_turn_preamble(&PreambleState {
        spoken_reply: None,
        persona: s(PERSONA),
        skill: s(SKILL),
        ..Default::default()
    });
    assert!(!off.preamble.contains("spoken-reply"));
    assert!(off.preamble.contains("Be terse."));
    assert!(off.preamble.contains("active-skill"));
    assert!(t1.preamble.find("spoken-reply").unwrap() > t1.preamble.find("active-skill").unwrap());
}

#[test]
fn ts_preamble_p_design_1_design_md_invariants_are_standing_guidance() {
    let design = "<design-invariants>\nHonor them: 8px grid, brand blue.\n</design-invariants>";
    let state = PreambleState {
        design_invariants: s(design),
        ..Default::default()
    };
    assert!(
        build_user_turn_preamble(&state)
            .preamble
            .contains("design-invariants")
    );
    assert!(
        build_user_turn_preamble(&state)
            .preamble
            .contains("8px grid")
    );
    assert!(
        !build_user_turn_preamble(&PreambleState::default())
            .preamble
            .contains("design-invariants")
    );
}

#[test]
fn block_order_is_persona_skill_profile_design_creator_spoken_memory() {
    let r = build_user_turn_preamble(&PreambleState {
        persona: s("P"),
        skill: s("K"),
        profile: "F".into(),
        design_invariants: s("D"),
        creator_mode: s("C"),
        spoken_reply: s("S"),
        memory_recall: s("M"),
        memory_recall_delivered: false,
    });
    assert_eq!(r.preamble, "P\n\nK\n\nF\n\nD\n\nC\n\nS\n\nM\n\n");
}

#[test]
fn empty_strings_are_absent_like_js_falsy() {
    let r = build_user_turn_preamble(&PreambleState {
        persona: s(""),
        skill: s(""),
        memory_recall: s(""),
        ..Default::default()
    });
    assert_eq!(r.preamble, "");
    assert!(!r.memory_recall_delivered);
}
