// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Ports of desktop/fleet_boards.test.ts plus characterization tests.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
mod common;

use common::Tmp;
use lucid_workspace::fleet_boards::*;
use serde_json::{Value, json};

type Out = Result<Boards, BoardsError>;

fn ok(r: Out) -> Boards {
    r.unwrap_or_else(|e| panic!("expected ok, got: {e}"))
}

fn refused(r: Out) -> String {
    match r {
        Ok(_) => panic!("expected a refusal"),
        Err(e) => e.to_string(),
    }
}

/// Boards with the given names, created in order (ids b1, b2, ...).
fn with_boards(names: &[&str]) -> Boards {
    names
        .iter()
        .fold(Boards::default(), |s, n| ok(create_board(&s, n)))
}

fn numbered(count: usize, prefix: &str) -> Vec<String> {
    (0..count).map(|i| format!("{prefix}{i}")).collect()
}

fn board(id: &str, name: &str, agents: &[&str], layout: BoardLayout, focus: Option<&str>) -> Board {
    Board {
        id: id.into(),
        name: name.into(),
        agents: agents.iter().map(|a| (*a).to_owned()).collect(),
        layout,
        focus: focus.map(Into::into),
    }
}

fn everything(layout: BoardLayout, focus: Option<&str>) -> Everything {
    Everything {
        layout,
        focus: focus.map(Into::into),
    }
}

#[test]
fn ts_fleet_boards_create_trims_the_name_appends_the_board_last_and_climbs_the_id() {
    let s = with_boards(&["Front end", "  Back end  "]);
    assert_eq!(
        s.boards,
        [
            board("b1", "Front end", &[], BoardLayout::Side, None),
            board("b2", "Back end", &[], BoardLayout::Side, None)
        ]
    );
    assert_eq!(s.next, 3);
}

#[test]
fn ts_fleet_boards_names_are_1_to_40_printable_characters_and_unique_ignoring_case() {
    let s = with_boards(&["Docs"]);
    assert_eq!(refused(create_board(&s, "   ")), "Give the board a name.");
    assert_eq!(
        ok(create_board(&s, &"x".repeat(40))).boards[1].name.len(),
        40
    );
    assert!(refused(create_board(&s, &"x".repeat(41))).contains("at most 40"));
    // Characters, not UTF-16 units.
    assert_eq!(ok(create_board(&s, &"🙂".repeat(40))).boards.len(), 2);
    assert!(refused(create_board(&s, "two\nlines")).contains("letters, numbers"));
    assert_eq!(
        refused(create_board(&s, "DOCS")),
        "There is already a board named \"DOCS\"."
    );
}

#[test]
fn ts_fleet_boards_at_most_24_boards() {
    let names = numbered(MAX_BOARDS, "Board ");
    let s = with_boards(&names.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(s.boards.len(), 24);
    assert!(refused(create_board(&s, "One more")).contains("at most 24 boards"));
}

#[test]
fn ts_fleet_boards_rename_keeps_the_rules_lets_a_board_change_its_own_case_and_refuses_an_unknown_id()
 {
    let s = with_boards(&["Docs", "Tests"]);
    assert_eq!(ok(rename_board(&s, "b1", "DOCS")).boards[0].name, "DOCS");
    assert!(refused(rename_board(&s, "b1", "tests")).contains("already a board"));
    assert_eq!(
        refused(rename_board(&s, "b1", "")),
        "Give the board a name."
    );
    assert_eq!(
        refused(rename_board(&s, "b9", "New")),
        "That board no longer exists."
    );
}

#[test]
fn ts_fleet_boards_remove_drops_only_that_board_and_ids_never_come_back() {
    let mut s = ok(add_agents(&with_boards(&["A", "B"]), "b2", &["lane-1"]));
    s = ok(add_agents(&s, "b1", &["lane-1"]));
    s = ok(remove_board(&s, "b2"));
    assert_eq!(
        s.boards,
        [board("b1", "A", &["lane-1"], BoardLayout::Side, None)]
    );
    assert_eq!(ok(create_board(&s, "C")).boards[1].id, "b3");
    assert_eq!(
        refused(remove_board(&s, "b2")),
        "That board no longer exists."
    );
}

#[test]
fn ts_fleet_boards_move_puts_a_board_at_the_new_index_and_lands_at_the_end_when_past_it() {
    let s = with_boards(&["A", "B", "C"]);
    let order = |r: Out| -> String { ok(r).boards.iter().map(|b| b.name.clone()).collect() };
    assert_eq!(order(move_board(&s, "b1", 2.0)), "BCA");
    assert_eq!(order(move_board(&s, "b3", 0.0)), "CAB");
    assert_eq!(order(move_board(&s, "b1", 99.0)), "BCA");
    assert_eq!(order(move_board(&s, "b3", -5.0)), "CAB");
    assert!(refused(move_board(&s, "b1", 1.5)).contains("Pick a place"));
    assert!(refused(move_board(&s, "b1", f64::NAN)).contains("Pick a place"));
    assert_eq!(
        refused(move_board(&s, "b7", 0.0)),
        "That board no longer exists."
    );
}

#[test]
fn ts_fleet_boards_agents_added_in_order_without_repeats_local_and_remote_keys_at_most_200_one_agent_on_several_boards()
 {
    let mut s = with_boards(&["A", "B"]);
    s = ok(add_agents(
        &s,
        "b1",
        &["lane-1", "rs:spoke-01:t7", "lane-1"],
    ));
    s = ok(add_agents(&s, "b1", &["rs:spoke-01:t7", "lane-2"]));
    s = ok(add_agents(&s, "b2", &["lane-1"]));
    assert_eq!(s.boards[0].agents, ["lane-1", "rs:spoke-01:t7", "lane-2"]);
    assert_eq!(s.boards[1].agents, ["lane-1"]);
    for bad in ["", "a\0b"] {
        assert_eq!(
            refused(add_agents(&s, "b1", &[bad])),
            "One of those is not an agent."
        );
    }

    let full = ok(add_agents(
        &with_boards(&["Full"]),
        "b1",
        &numbered(MAX_BOARD_AGENTS, "lane-"),
    ));
    assert_eq!(full.boards[0].agents.len(), 200);
    assert_eq!(
        ok(add_agents(&full, "b1", &["lane-0"])).boards[0]
            .agents
            .len(),
        200
    );
    assert!(refused(add_agents(&full, "b1", &["lane-200"])).contains("at most 200 agents"));
}

#[test]
fn ts_fleet_boards_dropping_an_agent_drops_a_focus_on_it_other_boards_keep_it() {
    let mut s = ok(add_agents(
        &with_boards(&["A", "B"]),
        "b1",
        &["lane-1", "lane-2"],
    ));
    s = ok(add_agents(&s, "b2", &["lane-1"]));
    s = ok(set_layout(&s, "b1", "focus", Some("lane-1")));
    s = ok(set_layout(&s, "b2", "focus", Some("lane-1")));
    s = ok(drop_agents(&s, "b1", &["lane-1", "not-there"]));
    assert_eq!(
        s.boards[0],
        board("b1", "A", &["lane-2"], BoardLayout::Focus, None)
    );
    assert_eq!(s.boards[1].focus.as_deref(), Some("lane-1"));
    assert_eq!(
        refused(drop_agents(&s, "b9", &["lane-2"])),
        "That board no longer exists."
    );
}

#[test]
fn ts_fleet_boards_layout_known_layouts_only_a_focus_must_be_on_the_board_a_focus_left_out_clears_it()
 {
    let mut s = ok(add_agents(&with_boards(&["A"]), "b1", &["lane-1"]));
    assert!(refused(set_layout(&s, "b1", "mosaic", None)).contains("side, grid4, focus or free"));
    assert_eq!(
        refused(set_layout(&s, "b4", "grid4", None)),
        "That board no longer exists."
    );
    s = ok(set_layout(&s, "b1", "focus", Some("lane-1")));
    assert_eq!(s.boards[0].focus.as_deref(), Some("lane-1"));
    assert_eq!(
        ok(set_layout(&s, "b1", "focus", Some("elsewhere"))).boards[0],
        board("b1", "A", &["lane-1"], BoardLayout::Focus, None)
    );
    assert_eq!(
        ok(set_layout(&s, "b1", "grid4", None)).boards[0].focus,
        None
    );
}

#[test]
fn ts_fleet_boards_everything_takes_any_agent_as_its_focus_and_is_never_stored_as_a_board() {
    let s = ok(set_layout(
        &Boards::default(),
        "all",
        "focus",
        Some("rs:spoke-02:t1"),
    ));
    assert_eq!(
        s.everything,
        everything(BoardLayout::Focus, Some("rs:spoke-02:t1"))
    );
    assert_eq!(s.boards, []);
    assert_eq!(
        ok(set_layout(&s, "all", "free", Some(""))).everything,
        everything(BoardLayout::Free, None)
    );
    assert!(refused(set_layout(&s, "all", "tiles", None)).contains("side, grid4, focus or free"));
}

#[test]
fn ts_fleet_boards_prune_forgets_agents_that_are_gone_from_every_board_and_every_focus() {
    let mut s = ok(add_agents(
        &with_boards(&["A", "B"]),
        "b1",
        &["lane-1", "lane-2", "rs:n:t"],
    ));
    s = ok(add_agents(&s, "b2", &["lane-2"]));
    s = ok(set_layout(&s, "b1", "focus", Some("lane-2")));
    s = ok(set_layout(&s, "b2", "focus", Some("lane-2")));
    s = ok(set_layout(&s, "all", "focus", Some("lane-2")));
    let kept = ok(set_layout(&s, "all", "focus", Some("rs:n:t")));

    let p = prune_boards(&s, &["lane-1", "rs:n:t"]);
    assert_eq!(
        p.boards,
        [
            board("b1", "A", &["lane-1", "rs:n:t"], BoardLayout::Focus, None),
            board("b2", "B", &[], BoardLayout::Focus, None)
        ]
    );
    assert_eq!(p.everything, everything(BoardLayout::Focus, None));
    assert_eq!(
        prune_boards(&kept, &["rs:n:t"]).everything,
        everything(BoardLayout::Focus, Some("rs:n:t"))
    );
    assert_eq!(p.next, s.next);
}

#[test]
fn ts_fleet_boards_parse_junk_reads_as_the_empty_default() {
    for junk in [
        json!(null),
        json!(7),
        json!("boards"),
        json!([]),
        json!({"v": 2, "boards": []}),
        json!({"boards": []}),
    ] {
        assert_eq!(parse_boards(&junk), Boards::default(), "{junk}");
    }
}

#[test]
fn ts_fleet_boards_parse_a_valid_file_round_trips_exactly() {
    let mut s = ok(add_agents(
        &with_boards(&["A", "B"]),
        "b2",
        &["lane-1", "rs:spoke:t"],
    ));
    s = ok(set_layout(&s, "b2", "focus", Some("rs:spoke:t")));
    s = ok(set_layout(&s, "all", "grid4", Some("lane-1")));
    s = ok(remove_board(&s, "b1"));
    let text = serde_json::to_string(&s).expect("serializes");
    let value: Value = serde_json::from_str(&text).expect("parses");
    assert_eq!(parse_boards(&value), s);
}

#[test]
fn ts_fleet_boards_parse_bad_boards_keys_and_unknown_fields_are_dropped_and_next_climbs_past_every_kept_id()
 {
    let raw = json!({
        "v": 1, "next": 2, "extra": true,
        "boards": [
            {"id": "b7", "name": "Good", "agents": ["lane-1", "lane-1", 5, "", "lane-2"], "layout": "grid4", "focus": "lane-9", "color": "red"},
            {"id": "b8", "name": "good", "agents": [], "layout": "side"},
            {"id": "b7", "name": "Again", "agents": [], "layout": "side"},
            {"id": "x1", "name": "Bad id", "agents": [], "layout": "side"},
            {"id": "b9", "name": "Bad layout", "agents": [], "layout": "mosaic"},
            {"id": "b10", "name": "  untrimmed ", "agents": [], "layout": "side"},
            {"id": "b11", "name": "y".repeat(41), "agents": [], "layout": "side"},
            "not a board",
            {"id": "b12", "name": "Focused", "agents": ["lane-3"], "layout": "focus", "focus": "lane-3"},
        ],
        "everything": {"layout": "nope", "focus": "lane-1"},
    });
    let got = parse_boards(&raw);
    assert_eq!(got.next, 13);
    assert_eq!(
        got.boards,
        [
            board(
                "b7",
                "Good",
                &["lane-1", "lane-2"],
                BoardLayout::Grid4,
                None
            ),
            board(
                "b12",
                "Focused",
                &["lane-3"],
                BoardLayout::Focus,
                Some("lane-3")
            )
        ]
    );
    assert_eq!(got.everything, everything(BoardLayout::Side, None));
}

#[test]
fn ts_fleet_boards_parse_caps_hold_on_a_hand_edited_file() {
    let boards: Vec<Value> = (0..30)
        .map(|i| json!({"id": format!("b{}", i + 1), "name": format!("B{i}"), "agents": numbered(250, "l"), "layout": "side"}))
        .collect();
    let s = parse_boards(
        &json!({"v": 1, "next": 1, "boards": boards, "everything": {"layout": "free"}}),
    );
    assert_eq!((s.boards.len(), s.boards[0].agents.len()), (24, 200));
    assert_eq!(s.next, 25);
    assert_eq!(s.everything, everything(BoardLayout::Free, None));
}

#[test]
fn ts_fleet_boards_store_a_missing_file_reads_as_the_default_an_update_is_saved_and_read_back() {
    let dir = Tmp::new("boards");
    let store = BoardsStore::open(dir.path());
    assert_eq!(store.read().expect("read"), Boards::default());
    let made = ok(store.update(|s| create_board(s, "Docs")));
    ok(store.update(|s| add_agents(s, "b1", &["lane-1"])));
    assert!(refused(store.update(|s| create_board(s, "docs"))).contains("already a board"));
    let back = BoardsStore::open(dir.path()).read().expect("read");
    assert_eq!(
        back.boards,
        [board("b1", "Docs", &["lane-1"], BoardLayout::Side, None)]
    );
    assert_eq!(back.next, made.next);
    let on_disk: Value = serde_json::from_str(&dir.read(BOARDS_FILE)).expect("json");
    assert_eq!(parse_boards(&on_disk), back);
}

#[test]
fn ts_fleet_boards_store_a_corrupt_file_is_never_overwritten_every_update_is_refused_and_its_bytes_stay_on_disk()
 {
    let dir = Tmp::new("boards");
    for bad in ["{ not json", "", "[]", r#"{"v":2,"boards":[{"id":"b1"}]}"#] {
        dir.write(BOARDS_FILE, bad);
        let store = BoardsStore::open(dir.path());
        assert_eq!(store.read().expect("read"), Boards::default(), "{bad}");
        let r = store.update(|s| create_board(s, "Fresh"));
        assert!(matches!(r, Err(BoardsError::Unreadable)), "{bad}: {r:?}");
        let none: &[&str] = &[];
        assert_eq!(
            refused(store.update(|s| Ok(prune_boards(s, none)))),
            BoardsError::Unreadable.to_string()
        );
        assert_eq!(dir.read(BOARDS_FILE), bad);
    }
    assert!(
        BoardsError::Unreadable
            .to_string()
            .contains("could not be read, so no change was saved")
    );
}

fn agents_body(body: &Value) -> Result<AgentsBody, String> {
    parse_agents_body(body).map_err(|e| e.to_string())
}

#[test]
fn ts_fleet_boards_agents_body_validated_in_full_any_bad_id_list_or_key_refuses_the_whole_request()
{
    let value = |add: &[&str], drop: &[&str]| {
        Ok(AgentsBody {
            id: "b1".into(),
            add: add.iter().map(|k| (*k).to_owned()).collect(),
            drop: drop.iter().map(|k| (*k).to_owned()).collect(),
        })
    };
    assert_eq!(
        agents_body(&json!({"id": "b1", "add": ["lane-2"], "drop": ["lane-1"]})),
        value(&["lane-2"], &["lane-1"])
    );
    assert_eq!(
        agents_body(&json!({"id": "b1", "add": ["rs:n:t"]})),
        value(&["rs:n:t"], &[])
    );
    let too_long = json!({"id": "b1", "add": numbered(MAX_BOARD_AGENTS + 1, "l")});
    for (body, error) in [
        (json!(null), "The request must be an object."),
        (json!({"add": ["lane-2"]}), "id must be a board id."),
        (
            json!({"id": "all", "add": ["lane-2"]}),
            "id must be a board id.",
        ),
        (
            json!({"id": "b1", "drop": ["lane-1"], "add": ["lane-2", 7]}),
            "add holds something that is not an agent key.",
        ),
        (
            json!({"id": "b1", "drop": ["lane-1", ""], "add": ["lane-2"]}),
            "drop holds something that is not an agent key.",
        ),
        (
            json!({"id": "b1", "add": "lane-2"}),
            "add must be a list of agent keys.",
        ),
        (
            json!({"id": "b1", "drop": {"0": "lane-1"}}),
            "drop must be a list of agent keys.",
        ),
        (
            json!({"id": "b1", "add": ["bad\nkey"]}),
            "add holds something that is not an agent key.",
        ),
        (too_long, "add can hold 200 agents at most."),
    ] {
        assert_eq!(agents_body(&body), Err(error.to_owned()), "{body}");
    }
}

#[test]
fn ts_fleet_boards_prune_body_live_must_be_a_list_of_agent_keys_missing_or_malformed_is_refused_never_read_as_none_live()
 {
    let parse = |body: Value| parse_prune_body(&body).map_err(|e| e.to_string());
    assert_eq!(
        parse(json!({"live": ["lane-1", "rs:n:t"]})),
        Ok(vec!["lane-1".to_owned(), "rs:n:t".to_owned()])
    );
    assert_eq!(parse(json!({"live": []})), Ok(Vec::new()));
    for (body, error) in [
        (json!({}), "live must be a list of agent keys."),
        (
            json!({"live": "lane-1"}),
            "live must be a list of agent keys.",
        ),
        (
            json!({"live": ["lane-1", null]}),
            "live holds something that is not an agent key.",
        ),
        (
            json!({"live": [""]}),
            "live holds something that is not an agent key.",
        ),
        (json!([]), "The request must be an object."),
    ] {
        assert_eq!(parse(body), Err(error.to_owned()));
    }
}

// ---- characterization ----

#[test]
fn char_fleet_boards_a_key_is_measured_in_utf16_units_and_a_name_in_characters() {
    assert!(is_agent_key(&"🙂".repeat(128)));
    assert!(!is_agent_key(&"🙂".repeat(129)));
    assert!(!is_agent_key("a\u{2028}b"));
    assert!(!is_agent_key("a\u{85}b"));
}

#[test]
fn char_fleet_boards_an_unreadable_path_is_an_error_and_is_never_replaced() {
    let dir = Tmp::new("boards");
    dir.mkdir(BOARDS_FILE);
    let store = BoardsStore::open(dir.path());
    assert!(matches!(store.read(), Err(BoardsError::Io(_))));
    assert!(matches!(
        store.update(|s| create_board(s, "Docs")),
        Err(BoardsError::Io(_))
    ));
    assert!(dir.path().join(BOARDS_FILE).is_dir());
}

#[test]
fn char_fleet_boards_a_lone_surrogate_name_does_not_make_the_file_unreadable() {
    let dir = Tmp::new("boards");
    dir.write(
        BOARDS_FILE,
        r#"{"v":1,"next":2,"boards":[{"id":"b1","name":"a\ud800","agents":[],"layout":"side"}]}"#,
    );
    let got = ok(BoardsStore::open(dir.path()).update(|s| create_board(s, "Docs")));
    assert_eq!(got.boards[0].name, "a\u{FFFD}");
}

#[test]
fn char_fleet_boards_an_unchanged_update_does_not_write() {
    let dir = Tmp::new("boards");
    let none: &[&str] = &[];
    ok(BoardsStore::open(dir.path()).update(|s| Ok(prune_boards(s, none))));
    assert!(!dir.exists(BOARDS_FILE));
}

#[test]
fn char_fleet_boards_two_stores_on_one_folder_lose_no_update() {
    let dir = Tmp::new("boards");
    std::thread::scope(|scope| {
        for side in ["a", "b"] {
            let store = BoardsStore::open(dir.path());
            scope.spawn(move || {
                for i in 0..10 {
                    ok(store.update(|s| create_board(s, &format!("{side}{i}"))));
                }
            });
        }
    });
    let boards = BoardsStore::open(dir.path()).read().expect("read").boards;
    assert_eq!(boards.len(), 20);
}
