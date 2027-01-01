// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/meetings_panel.test.ts`.

use lucid_api::voice::{
    MeetingDetailReply, MeetingDetailView, MeetingTodoView, MeetingsView, UpcomingEvent,
};
use lucid_ui::meetings::{
    DETAIL_UNKNOWN_NOTE, DetailPane, DetailTodo, LOCKED_NOTE, ListPane, MeetingContent,
    NO_MEETINGS_NOTE, PairedList, TODOS_UNREADABLE_NOTE, TodoStatus, decisions_from_notes,
    detail_pane, detail_todos, list_pane, summary_from_notes, upcoming_card,
};
use serde_json::{Value, json};

const FILE: &str = "2026-09-18_14-05_zoom.json.enc";
const TASK: &str = "Operator to draft the pricing page";

fn merge(mut base: Value, over: Value) -> Value {
    let Value::Object(over) = over else {
        panic!("object")
    };
    for (k, v) in over {
        base[k] = v;
    }
    base
}

fn row(over: Value) -> Value {
    merge(
        json!({"filename": FILE, "date": "2026-09-18 14:05", "app": "zoom", "title": "Pricing sync",
               "duration": "42m", "todos": 2, "hasVideo": false}),
        over,
    )
}

fn view(over: Value) -> MeetingsView {
    serde_json::from_value(merge(
        json!({"installed": true, "paired": true, "locked": false, "total": 1, "limit": 50,
               "offset": 0, "rows": [row(json!({}))], "openTodos": [], "upcoming": null,
               "error": null, "dashboardUrl": "http://127.0.0.1:6123/"}),
        over,
    ))
    .expect("view")
}

fn detail_json(over: Value) -> Value {
    merge(
        json!({"filename": FILE, "app": "zoom", "title": "Pricing sync",
               "start": "2026-09-18T14:05:00", "end": "2026-09-18T14:47:00",
               "notes": "## Summary\nWe agreed the new tiering.\n\n## Decisions\n- Ship tier 3 in October\n- Drop the annual discount\n",
               "todos": [TASK], "hasVideo": false}),
        over,
    )
}

fn detail(over: Value) -> MeetingDetailView {
    serde_json::from_value(detail_json(over)).expect("detail")
}

fn open_todo(meeting_file: &str) -> MeetingTodoView {
    serde_json::from_value(
        json!({"id": "a1", "todo": TASK, "meetingDate": "2026-09-18 14:05",
        "app": "zoom", "meetingFile": meeting_file, "done": false}),
    )
    .expect("todo")
}

fn reply(over: Value) -> MeetingDetailReply {
    serde_json::from_value(merge(
        json!({"ok": true, "locked": false, "meeting": detail_json(json!({})), "error": null}),
        over,
    ))
    .expect("reply")
}

fn paired(pane: ListPane) -> PairedList {
    let ListPane::Paired(list) = pane else {
        panic!("not paired: {pane:?}")
    };
    *list
}

fn content(pane: DetailPane) -> MeetingContent {
    let DetailPane::Meeting(m) = pane else {
        panic!("not a meeting: {pane:?}")
    };
    *m
}

#[test]
fn no_hub_is_the_install_row() {
    let v = view(json!({"installed": false, "paired": false, "rows": [], "total": 0}));
    assert_eq!(list_pane(&v, "", None), ListPane::NotInstalled);
}

#[test]
fn a_refused_hub_address_says_so() {
    let v = view(
        json!({"installed": false, "paired": false, "error": "LUCID_MEETING_HUB_URL must be http://"}),
    );
    assert_eq!(
        list_pane(&v, "", None),
        ListPane::Refused("LUCID_MEETING_HUB_URL must be http://".into())
    );
}

#[test]
fn unpaired_offers_the_code() {
    let v = view(json!({"paired": false}));
    assert_eq!(list_pane(&v, "", None), ListPane::Unpaired);
}

#[test]
fn locked_keeps_the_rows_and_says_why() {
    let v = view(json!({"locked": true, "rows": [row(json!({"duration": null, "todos": 0}))]}));
    let list = paired(list_pane(&v, "", None));
    assert_eq!(list.notices, [LOCKED_NOTE]);
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].duration, None);
    assert_eq!(list.rows[0].actions, None);
    assert_eq!(list.empty, None);
}

#[test]
fn row_chips_and_selection() {
    let v = view(
        json!({"rows": [row(json!({"hasVideo": true})), row(json!({"filename": "b", "todos": 1, "duration": "", "date": ""}))]}),
    );
    let list = paired(list_pane(&v, "", Some(FILE)));
    let a = &list.rows[0];
    assert_eq!(
        (
            a.date.as_str(),
            a.duration.as_deref(),
            a.actions.as_deref(),
            a.video,
            a.selected
        ),
        ("2026-09-18", Some("42m"), Some("2 actions"), true, true)
    );
    let b = &list.rows[1];
    assert_eq!(
        (
            b.date.as_str(),
            b.duration.as_deref(),
            b.actions.as_deref(),
            b.selected
        ),
        ("", None, Some("1 action"), false)
    );
}

#[test]
fn a_locked_search_miss_explains_the_lock() {
    let v = view(json!({"locked": true, "rows": [], "total": 0}));
    assert_eq!(
        paired(list_pane(&v, " pricing ", None)).empty.as_deref(),
        Some("No meeting matches \"pricing\". Unlock the Hub to search inside your notes.")
    );
    let v = view(json!({"rows": [], "total": 0}));
    assert_eq!(
        paired(list_pane(&v, "pricing", None)).empty.as_deref(),
        Some("No meeting matches \"pricing\".")
    );
}

#[test]
fn an_empty_library_says_so() {
    let v = view(json!({"rows": [], "total": 0}));
    let list = paired(list_pane(&v, "  ", None));
    assert_eq!(list.empty.as_deref(), Some(NO_MEETINGS_NOTE));
    assert!(list.notices.is_empty(), "{:?}", list.notices);
}

#[test]
fn a_hub_error_wins_over_the_unread_todo_notice() {
    let v = view(json!({"openTodos": null, "error": "nope"}));
    assert_eq!(
        paired(list_pane(&v, "", None)).notices,
        ["The Meeting Hub refused that request: nope"]
    );
    let v = view(json!({"openTodos": null, "locked": true}));
    assert_eq!(
        paired(list_pane(&v, "", None)).notices,
        [LOCKED_NOTE, TODOS_UNREADABLE_NOTE]
    );
}

#[test]
fn more_rows_than_the_page() {
    let v = view(json!({"total": 9}));
    assert_eq!(
        paired(list_pane(&v, "", None)).more.as_deref(),
        Some("Showing 1 of 9. Narrow the search to find an older meeting.")
    );
    assert_eq!(paired(list_pane(&view(json!({})), "", None)).more, None);
}

#[test]
fn upcoming_card_shows_minutes() {
    let ev: UpcomingEvent =
        serde_json::from_value(json!({"subject": "Board review", "start": "2026-09-22T09:00:00"}))
            .expect("event");
    let card = upcoming_card(&ev);
    assert_eq!(card.subject, "Board review");
    assert_eq!(card.when.as_deref(), Some("2026-09-22 09:00"));
    let v = view(json!({"upcoming": {"subject": "S", "start": ""}}));
    let card = paired(list_pane(&v, "", None)).upcoming.expect("card");
    assert_eq!(card.when, None);
}

#[test]
fn decisions_lose_bullets_and_headings_are_tolerant() {
    assert_eq!(
        decisions_from_notes(&detail(json!({})).notes),
        ["Ship tier 3 in October", "Drop the annual discount"]
    );
    assert_eq!(
        decisions_from_notes("### decisions:\r\n* Keep the SLA\r\n\r\n"),
        ["Keep the SLA"]
    );
    assert_eq!(
        decisions_from_notes("## Decisions :\n- Ship it"),
        ["Ship it"]
    );
    assert_eq!(
        summary_from_notes("## Summary\r\nWe agreed.\r\nThen we left.\r\n"),
        "We agreed.\nThen we left."
    );
}

#[test]
fn a_missing_section_yields_nothing() {
    assert_eq!(
        decisions_from_notes("## Summary\nno decisions here\n"),
        Vec::<String>::new()
    );
    assert_eq!(
        summary_from_notes("## Summary\nWe agreed.\n## Decisions\n- x\n"),
        "We agreed."
    );
}

fn todo_item(text: &str, id: Option<&str>, status: TodoStatus) -> DetailTodo {
    DetailTodo {
        text: text.into(),
        id: id.map(Into::into),
        status,
    }
}

#[test]
fn an_open_item_carries_its_id_and_a_dropped_one_is_done() {
    let d = detail(json!({"todos": [TASK, "Mail the deck"]}));
    assert_eq!(
        detail_todos(&d, Some(&[open_todo(FILE)])),
        [
            todo_item(TASK, Some("a1"), TodoStatus::Open),
            todo_item("Mail the deck", None, TodoStatus::Done)
        ]
    );
}

#[test]
fn another_meetings_item_lends_no_id() {
    assert_eq!(
        detail_todos(&detail(json!({})), Some(&[open_todo("other")])),
        [todo_item(TASK, None, TodoStatus::Done)]
    );
}

#[test]
fn an_unread_open_list_makes_everything_unknown() {
    assert_eq!(
        detail_todos(&detail(json!({})), None),
        [todo_item(TASK, None, TodoStatus::Unknown)]
    );
    let m = content(detail_pane(Some(&reply(json!({}))), None));
    assert!(m.todos_unknown, "{DETAIL_UNKNOWN_NOTE}");
}

#[test]
fn detail_states() {
    assert_eq!(detail_pane(None, Some(&[])), DetailPane::Pick);
    assert_eq!(
        detail_pane(Some(&reply(json!({"meeting": null}))), Some(&[])),
        DetailPane::Pick
    );
    assert_eq!(
        detail_pane(
            Some(&reply(json!({"locked": true, "meeting": null}))),
            Some(&[])
        ),
        DetailPane::Locked
    );
    assert_eq!(
        detail_pane(
            Some(&reply(
                json!({"locked": true, "error": "meeting not found"})
            )),
            Some(&[])
        ),
        DetailPane::Error("meeting not found".into())
    );
}

#[test]
fn detail_content() {
    let m = content(detail_pane(Some(&reply(json!({}))), Some(&[])));
    assert_eq!(
        (m.title.as_str(), m.start.as_str(), m.app.as_str()),
        ("Pricing sync", "2026-09-18 14:05", "zoom")
    );
    assert_eq!(m.summary.as_deref(), Some("We agreed the new tiering."));
    assert_eq!(m.decisions.len(), 2);
    assert!(!m.todos_unknown, "the open list was read");
    let empty = reply(json!({"meeting": detail_json(json!({"notes": "", "todos": []}))}));
    let m = content(detail_pane(Some(&empty), None));
    assert_eq!(m.summary, None);
    assert!(!m.todos_unknown, "no items, no unknown note to show");
}
