// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/collab/turn_journal.test.ts` (12 tests).

use lucid_relay_client::lane_transcript::LaneToolCode;
use lucid_relay_client::turn_journal::{
    DEFAULT_REPLAY_BUDGET_BYTES, GateBlock, JournalEvent, MAX_BLOCKS_PER_TURN, MAX_TOOLS_PER_TURN,
    Role, THINKING_CLIP, TOOL_CODE_CLIP, TOOL_INPUT_CLIP, TRANSCRIPT_CLIP, ToolRecord, ToolStart,
    TranscriptTurn, TurnJournal, bound_transcript, clip,
};
use serde_json::Value;

fn token(t: &str) -> JournalEvent {
    JournalEvent::Token(t.into())
}

fn thinking(t: &str) -> JournalEvent {
    JournalEvent::Thinking(t.into())
}

fn done(t: Option<&str>) -> JournalEvent {
    JournalEvent::Done {
        text: t.map(Into::into),
    }
}

fn tool(id: &str, name: &str, detail: &str) -> ToolStart {
    ToolStart {
        id: Some(id.into()),
        name: name.into(),
        detail: detail.into(),
        ..ToolStart::default()
    }
}

fn meta(id: &str, ok: Option<bool>, elapsed_ms: Option<f64>) -> JournalEvent {
    JournalEvent::ToolMeta {
        id: id.into(),
        ok,
        elapsed_ms,
    }
}

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

fn seqs(turns: &[TranscriptTurn]) -> Vec<u64> {
    turns.iter().filter_map(|t| t.seq).collect()
}

fn tools_of(turn: &TranscriptTurn) -> &[ToolRecord] {
    turn.tools.as_deref().expect("turn has tools")
}

#[test]
fn ts_turn_journal_user_1_assistant_minted_lazily_2_next_user_settles_and_takes_3() {
    let mut j = TurnJournal::default();
    assert_eq!(j.user("hi", None), 1);
    assert_eq!(j.live(), None);
    assert_eq!(j.fold(token("he")), Some(2));
    assert_eq!(j.fold(token("llo")), Some(2));
    let mut expected = TranscriptTurn::new(Role::Assistant, "hello");
    expected.seq = Some(2);
    expected.live = true;
    assert_eq!(j.live(), Some(expected));
    assert_eq!(j.last_settled_seq(), 1);
    assert_eq!(j.user("again", Some("bob")), 3);
    assert_eq!(j.live(), None);
    let turns = j.since(None).turns;
    let got: Vec<_> = turns
        .iter()
        .map(|t| (t.seq, t.role, t.text.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (Some(1), Role::User, "hi"),
            (Some(2), Role::Assistant, "hello"),
            (Some(3), Role::User, "again")
        ]
    );
    assert_eq!(turns[2].from.as_deref(), Some("bob"));
    assert_eq!(turns[0].from, None);
}

#[test]
fn ts_turn_journal_status_events_fold_to_none_and_mint_nothing() {
    let mut j = TurnJournal::default();
    assert_eq!(j.fold(JournalEvent::Other), None);
    assert_eq!(j.fold(meta("x", Some(true), None)), None);
    assert_eq!(j.fold(done(None)), None);
    assert_eq!(j.live(), None);
    assert_eq!(j.user("q", None), 1);
}

#[test]
fn ts_turn_journal_folds_every_event_into_one_rich_settled_turn() {
    let mut j = TurnJournal::default();
    j.user("do it", None);
    assert_eq!(j.fold(thinking("plan ")), Some(2));
    assert_eq!(j.fold(thinking("more")), Some(2));
    let code = LaneToolCode {
        path: "a.ts".into(),
        old_text: Some("a\nb\n".into()),
        new_text: Some("a\nc\nd\n".into()),
        ..LaneToolCode::default()
    };
    let mut edit = tool("t1", "edit", "a.ts");
    edit.code = Some(code.clone());
    edit.intent = Some("Fixing it".into());
    assert_eq!(j.fold(JournalEvent::Tool(edit)), Some(2));
    let mut bash = tool("t2", "bash", "ls");
    bash.input = Some("ls -la".into());
    assert_eq!(j.fold(JournalEvent::Tool(bash)), Some(2));
    assert_eq!(j.fold(meta("t1", Some(true), Some(42.0))), Some(2));
    assert_eq!(j.fold(meta("nope", Some(false), None)), None);
    assert_eq!(
        j.fold(JournalEvent::Block {
            reason: "secret".into(),
            severity: "high".into()
        }),
        Some(2)
    );
    assert_eq!(j.fold(token("streamed")), Some(2));
    assert_eq!(j.fold(done(Some("authoritative"))), Some(2));
    assert_eq!(j.live(), None);
    let turn = j.since(None).turns.remove(1);
    assert_eq!(turn.seq, Some(2));
    assert_eq!(turn.text, "authoritative");
    assert_eq!(turn.thinking.as_deref(), Some("plan more"));
    assert_eq!(
        turn.blocks,
        Some(vec![GateBlock {
            reason: "secret".into(),
            severity: "high".into()
        }])
    );
    assert_eq!(
        tools_of(&turn),
        [
            ToolRecord {
                id: Some("t1".into()),
                name: "edit".into(),
                detail: "a.ts".into(),
                code: Some(code),
                intent: Some("Fixing it".into()),
                ok: Some(true),
                elapsed_ms: Some(42.0),
                add: Some(2),
                del: Some(1),
                input: None,
            },
            ToolRecord {
                id: Some("t2".into()),
                name: "bash".into(),
                detail: "ls".into(),
                input: Some("ls -la".into()),
                ..ToolRecord::default()
            },
        ]
    );
}

#[test]
fn ts_turn_journal_done_without_text_keeps_streamed_and_no_response_settles_empty() {
    let mut j = TurnJournal::default();
    j.fold(token("partial"));
    assert_eq!(j.fold(done(None)), Some(1));
    let mut first = TranscriptTurn::new(Role::Assistant, "partial");
    first.seq = Some(1);
    assert_eq!(j.since(None).turns[0], first);
    assert_eq!(j.fold(JournalEvent::NoResponse), Some(2));
    let mut second = TranscriptTurn::new(Role::Assistant, "");
    second.seq = Some(2);
    assert_eq!(j.since(None).turns[1], second);
}

#[test]
fn ts_turn_journal_live_and_since_hand_out_copies() {
    let mut j = TurnJournal::default();
    let mut write = tool("t1", "write", "f");
    write.code = Some(LaneToolCode {
        path: "f".into(),
        content: Some("x\n".into()),
        ..LaneToolCode::default()
    });
    j.fold(JournalEvent::Tool(write));
    let mut live = j.live().expect("live turn");
    if let Some(code) = live.tools.as_mut().and_then(|t| t[0].code.as_mut()) {
        code.content = Some("TAMPERED".into());
    }
    live.text = "TAMPERED".into();
    let again = j.live().expect("live turn");
    let code = tools_of(&again)[0].code.as_ref().expect("code");
    assert_eq!(code.content.as_deref(), Some("x\n"));
    assert_eq!(again.text, "");
    j.fold(done(Some("ok")));
    let mut got = j.since(None).turns;
    got[0].tools = Some(Vec::new());
    got.clear();
    assert_eq!(tools_of(&j.since(None).turns[0]).len(), 1);
}

#[test]
fn ts_turn_journal_caps_text_thinking_code_input_and_tool_count() {
    let mut j = TurnJournal::default();
    j.fold(token(&"a".repeat(TRANSCRIPT_CLIP + 500)));
    j.fold(token("b"));
    j.fold(thinking(&"t".repeat(THINKING_CLIP + 10)));
    for i in 0..MAX_TOOLS_PER_TURN + 5 {
        let mut t = tool(&format!("t{i}"), "write", "big");
        t.code = Some(LaneToolCode {
            path: "p".into(),
            content: Some("c".repeat(TOOL_CODE_CLIP + 10)),
            ..LaneToolCode::default()
        });
        t.input = Some("i".repeat(TOOL_INPUT_CLIP + 10));
        j.fold(JournalEvent::Tool(t));
    }
    j.fold(done(None));
    let turn = j.since(None).turns.remove(0);
    assert_eq!(units(&turn.text), TRANSCRIPT_CLIP + 1);
    assert!(turn.text.ends_with('\u{2026}'));
    assert_eq!(turn.thinking.as_deref().map(units), Some(THINKING_CLIP + 1));
    let tools = tools_of(&turn);
    assert_eq!(tools.len(), MAX_TOOLS_PER_TURN);
    let content = tools[0].code.as_ref().and_then(|c| c.content.as_deref());
    assert_eq!(content.map(units), Some(TOOL_CODE_CLIP + 1));
    assert_eq!(
        tools[0].input.as_deref().map(units),
        Some(TOOL_INPUT_CLIP + 1)
    );
    assert_eq!(tools[0].add, Some(1));
}

fn filled(max_turns: usize, n: usize) -> TurnJournal {
    let mut j = TurnJournal::with_max_turns(max_turns);
    for i in 0..n {
        j.user(&format!("u{}", i + 1), None);
    }
    j
}

#[test]
fn ts_turn_journal_returns_only_turns_after_since() {
    let j = filled(10, 6);
    let r = j.since(Some(4));
    assert_eq!(seqs(&r.turns), [5, 6]);
    assert!(r.complete);
    let r = j.since(Some(6));
    assert!(r.turns.is_empty() && r.complete);
    assert_eq!(j.since(Some(0)).turns.len(), 6);
}

#[test]
fn ts_turn_journal_flags_incomplete_once_a_turn_after_since_fell_out() {
    let j = filled(4, 10);
    assert_eq!(seqs(&j.since(None).turns), [7, 8, 9, 10]);
    assert!(j.since(None).complete);
    assert!(j.since(Some(6)).complete);
    assert_eq!(seqs(&j.since(Some(6)).turns), [7, 8, 9, 10]);
    assert!(!j.since(Some(5)).complete);
    assert!(!j.since(Some(0)).complete);
    assert!(j.since(Some(10)).complete);
    assert_eq!(j.last_settled_seq(), 10);
}

#[test]
fn ts_turn_journal_appends_the_live_turn_last_marked_live() {
    let mut j = filled(10, 3);
    j.fold(token("wip"));
    let r = j.since(Some(2));
    let got: Vec<_> = r.turns.iter().map(|t| (t.seq, t.live)).collect();
    assert_eq!(got, [(Some(3), false), (Some(4), true)]);
    assert_eq!(seqs(&j.since(Some(4)).turns), [4]);
}

fn turn(i: u64, code: usize, think: usize) -> TranscriptTurn {
    let mut t = TranscriptTurn::new(Role::Assistant, format!("turn {i}"));
    t.seq = Some(i);
    if think > 0 {
        t.thinking = Some("x".repeat(think));
    }
    if code > 0 {
        t.tools = Some(vec![ToolRecord {
            id: Some(format!("t{i}")),
            name: "write".into(),
            detail: "f".into(),
            code: Some(LaneToolCode {
                path: format!("f{i}.ts"),
                content: Some("x".repeat(code)),
                ..LaneToolCode::default()
            }),
            add: Some(7),
            del: Some(2),
            ..ToolRecord::default()
        }]);
    }
    t
}

/// The UTF-8 size of the turns' JSON, which is what the budget counts.
fn json_len(turns: &[TranscriptTurn]) -> usize {
    Value::Array(turns.iter().map(TranscriptTurn::to_json).collect())
        .to_string()
        .len()
}

fn code_of(turn: &TranscriptTurn) -> &LaneToolCode {
    tools_of(turn)[0].code.as_ref().expect("code")
}

#[test]
fn ts_turn_journal_bound_returns_untrimmed_copies_under_budget() {
    let input = vec![turn(1, 100, 50)];
    let r = bound_transcript(&input, 10_000);
    assert!(!r.trimmed);
    assert_eq!(r.turns, input);
}

#[test]
fn ts_turn_journal_bound_sheds_code_oldest_first_before_thinking() {
    let input = vec![turn(1, 1000, 100), turn(2, 1000, 100)];
    let r = bound_transcript(&input, json_len(&input) - 500);
    assert!(!r.trimmed);
    let first = &tools_of(&r.turns[0])[0];
    assert_eq!(
        first.code,
        Some(LaneToolCode {
            path: "f1.ts".into(),
            ..LaneToolCode::default()
        })
    );
    assert_eq!((first.add, first.del), (Some(7), Some(2)));
    assert_eq!(
        code_of(&r.turns[1]).content.as_deref(),
        Some("x".repeat(1000).as_str())
    );
    assert_eq!(
        r.turns[0].thinking.as_deref(),
        Some("x".repeat(100).as_str())
    );
}

#[test]
fn ts_turn_journal_bound_sheds_thinking_then_drops_whole_turns() {
    let input = vec![turn(1, 1000, 1000), turn(2, 1000, 1000), turn(3, 0, 1000)];
    let mut stripped = input.clone();
    for t in &mut stripped {
        t.thinking = None;
        for x in t.tools.iter_mut().flatten() {
            if let Some(code) = &mut x.code {
                code.content = None;
            }
        }
    }
    let bare = json_len(&stripped);
    let big = "x".repeat(1000);
    let r1 = bound_transcript(&input, bare + 2 * 1000 + 100);
    assert!(!r1.trimmed);
    assert_eq!(r1.turns.len(), 3);
    assert!(
        r1.turns
            .iter()
            .all(|t| t.tools.is_none() || code_of(t).content.is_none())
    );
    assert_eq!(r1.turns[0].thinking, None);
    assert_eq!(r1.turns[1].thinking.as_deref(), Some(big.as_str()));
    assert_eq!(r1.turns[2].thinking.as_deref(), Some(big.as_str()));
    let r2 = bound_transcript(&input, bare - 10);
    assert!(r2.trimmed);
    assert_eq!(seqs(&r2.turns), [2, 3]);
    assert!(r2.turns.iter().all(|t| t.thinking.is_none()));
}

// Not in the TS file: clip counts UTF-16 units, and Debug never prints conversation text.
#[test]
fn clip_counts_utf16_units_and_a_split_pair_shows_the_replacement_char() {
    assert_eq!(clip("ab\u{1f600}", 4), "ab\u{1f600}");
    assert_eq!(clip("ab\u{1f600}", 3), "ab\u{fffd}\u{2026}");
    assert_eq!(clip("\u{1f600}\u{1f600}", 2), "\u{1f600}\u{2026}");
}

#[test]
fn stricter_than_the_original_every_journal_field_is_bounded() {
    let long = "x".repeat(5_000);
    let mut j = TurnJournal::default();
    j.user("q", Some(&long));
    let mut t = tool(&long, &long, &long);
    t.intent = Some(long.clone());
    t.code = Some(LaneToolCode {
        path: long.clone(),
        ..LaneToolCode::default()
    });
    j.fold(JournalEvent::Tool(t));
    for _ in 0..MAX_BLOCKS_PER_TURN + 5 {
        j.fold(JournalEvent::Block {
            reason: long.clone(),
            severity: long.clone(),
        });
    }
    let turns = j.since(None).turns;
    let short = Some(1_025);
    assert_eq!(turns[0].from.as_deref().map(units), short);
    let rec = &tools_of(&turns[1])[0];
    // An id is matched whole, so an over-long one is dropped, not clipped.
    assert_eq!(rec.id, None);
    assert_eq!(Some(units(&rec.name)), short);
    assert_eq!(rec.intent.as_deref().map(units), short);
    assert_eq!(rec.code.as_ref().map(|c| units(&c.path)), short);
    let blocks = turns[1].blocks.as_deref().expect("blocks");
    assert_eq!(blocks.len(), MAX_BLOCKS_PER_TURN);
    assert_eq!(Some(units(&blocks[0].reason)), short);
    assert_eq!(Some(units(&blocks[0].severity)), short);
}

#[test]
fn stricter_than_the_original_a_tool_call_id_is_kept_up_to_the_field_clip() {
    let mut j = TurnJournal::default();
    let at = "i".repeat(1_024);
    j.fold(JournalEvent::Tool(tool(&at, "bash", "")));
    j.fold(JournalEvent::Tool(tool(&format!("{at}i"), "bash", "")));
    let live = j.live().expect("live");
    let ids: Vec<Option<&str>> = tools_of(&live).iter().map(|t| t.id.as_deref()).collect();
    assert_eq!(ids, [Some(at.as_str()), None]);
}

#[test]
fn stricter_than_the_original_the_replay_budget_counts_bytes() {
    let wide = "\u{6f22}".repeat(TRANSCRIPT_CLIP);
    let input: Vec<TranscriptTurn> = (1..=40)
        .map(|i| {
            let mut t = TranscriptTurn::new(Role::Assistant, wide.clone());
            t.seq = Some(i);
            t.thinking = Some(wide.clone());
            t
        })
        .collect();
    let r = bound_transcript(&input, DEFAULT_REPLAY_BUDGET_BYTES);
    assert!(r.trimmed);
    assert!(json_len(&r.turns) <= DEFAULT_REPLAY_BUDGET_BYTES);
    assert_eq!(r.turns.last().and_then(|t| t.seq), Some(40));
}

#[test]
fn a_tool_time_that_is_not_finite_is_ignored() {
    let mut j = TurnJournal::default();
    j.fold(JournalEvent::Tool(tool("t1", "bash", "")));
    for ms in [5.0, f64::NAN, f64::INFINITY] {
        j.fold(JournalEvent::ToolMeta {
            id: "t1".into(),
            ok: None,
            elapsed_ms: Some(ms),
        });
        let live = j.live().expect("live");
        assert_eq!(tools_of(&live)[0].elapsed_ms, Some(5.0), "{ms}");
    }
}

#[test]
fn kept_as_in_the_original_a_delta_that_fills_the_clip_exactly_ends_the_answer_unmarked() {
    let mut j = TurnJournal::default();
    j.fold(token(&"a".repeat(TRANSCRIPT_CLIP)));
    assert_eq!(j.live().map(|t| units(&t.text)), Some(TRANSCRIPT_CLIP));
    j.fold(token("b"));
    assert_eq!(j.live().map(|t| units(&t.text)), Some(TRANSCRIPT_CLIP));
}

#[test]
fn debug_redacts_conversation_text() {
    let mut j = TurnJournal::default();
    j.user("SECRET-PROMPT", Some("SECRET-NAME"));
    let mut t = tool("SECRET-ID", "SECRET-TOOL", "SECRET-DETAIL");
    t.input = Some("SECRET-INPUT".into());
    t.intent = Some("SECRET-INTENT".into());
    let event = JournalEvent::Tool(t);
    let block = JournalEvent::Block {
        reason: "SECRET-REASON".into(),
        severity: "SECRET-SEVERITY".into(),
    };
    let meta = JournalEvent::ToolMeta {
        id: "SECRET-ID".into(),
        ok: None,
        elapsed_ms: None,
    };
    let mut printed = vec![
        format!("{event:?}"),
        format!("{block:?}"),
        format!("{meta:?}"),
        format!("{:?}", token("SECRET-TOKEN")),
        format!("{:?}", done(Some("SECRET-DONE"))),
    ];
    j.fold(event);
    j.fold(block);
    j.fold(thinking("SECRET-THOUGHT"));
    printed.push(format!("{j:?} {:?} {:?}", j.live(), j.since(None)));
    printed.push(format!(
        "{:?}",
        bound_transcript(&j.since(None).turns, 10_000)
    ));
    let printed = printed.join(" ");
    assert!(!printed.contains("SECRET"), "{printed}");
}
