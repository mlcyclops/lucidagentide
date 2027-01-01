// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The context-menu item model (`desktop/renderer/ctxmenu.ts`, P-SECACK.1, P-COPY.1, P-PUSH.PAR1).
//!
//! Which entries a text field's right-click menu offers, the read-only Copy menu, the splice math
//! Cut and Paste run on, and the long-press thresholds. The egui menu is
//! [`super::text_field`](super::text_field::text_field).

/// A text field's menu action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of ctxmenu.ts CtxAction"
)]
pub enum CtxAction {
    /// Cut the selection.
    Cut,
    /// Copy the selection.
    Copy,
    /// Paste at the caret.
    Paste,
    /// Select everything.
    SelectAll,
}

/// One menu entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CtxItem<A> {
    /// What it does.
    pub act: A,
    /// Visible label.
    pub label: &'static str,
    /// Shortcut hint; empty for none.
    pub kbd: &'static str,
    /// Actionable.
    pub enabled: bool,
}

/// The field a menu opened on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CtxTargetState {
    /// The field accepts input.
    pub editable: bool,
    /// Some text is selected.
    pub has_selection: bool,
    /// A password field: Cut and Copy never enable.
    pub secret: bool,
}

/// The field menu: which entries exist and which are actionable.
pub fn menu_items_for(s: CtxTargetState) -> [CtxItem<CtxAction>; 4] {
    let item = |act, label, kbd, enabled| CtxItem {
        act,
        label,
        kbd,
        enabled,
    };
    [
        item(
            CtxAction::Cut,
            "Cut",
            "Ctrl+X",
            s.editable && s.has_selection && !s.secret,
        ),
        item(
            CtxAction::Copy,
            "Copy",
            "Ctrl+C",
            s.has_selection && !s.secret,
        ),
        item(CtxAction::Paste, "Paste", "Ctrl+V", s.editable),
        item(CtxAction::SelectAll, "Select all", "Ctrl+A", true),
    ]
}

/// A read-only content menu action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "the closed set of ctxmenu.ts ReadonlyAct"
)]
pub enum ReadonlyAct {
    /// Copy the selection.
    Copy,
    /// Copy the whole code block.
    CopyCode,
    /// Copy the whole answer.
    CopyMsg,
}

/// Where a read-only right-click landed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadonlyCtxState {
    /// Inside a code fence.
    pub in_code: bool,
    /// Some text is selected.
    pub has_selection: bool,
    /// On an answer that copies as a whole.
    pub in_message: bool,
}

/// The read-only entries; empty when there is nothing to copy (the right-click keeps its default).
pub fn readonly_menu_items_for(s: ReadonlyCtxState) -> Vec<CtxItem<ReadonlyAct>> {
    let mut items = Vec::new();
    if s.has_selection {
        items.push(CtxItem {
            act: ReadonlyAct::Copy,
            label: "Copy",
            kbd: "Ctrl+C",
            enabled: true,
        });
    }
    if s.in_code {
        items.push(CtxItem {
            act: ReadonlyAct::CopyCode,
            label: "Copy code block",
            kbd: "",
            enabled: true,
        });
    }
    if s.in_message {
        items.push(CtxItem {
            act: ReadonlyAct::CopyMsg,
            label: "Copy answer",
            kbd: "",
            enabled: true,
        });
    }
    items
}

/// A splice result: the new value and the caret (a char index) after the insert.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Spliced {
    /// The new value.
    pub value: String,
    /// Caret after the insert, in chars.
    pub caret: usize,
}

/// Replace chars `[start, end)` of `value` with `insert`. Reversed or out-of-range offsets are
/// clamped, so a stale selection cannot corrupt the text.
pub fn splice_text(value: &str, start: usize, end: usize, insert: &str) -> Spliced {
    let len = value.chars().count();
    let (a, b) = (
        start.min(len).min(end.min(len)),
        start.min(len).max(end.min(len)),
    );
    let byte = |n: usize| value.char_indices().nth(n).map_or(value.len(), |(i, _)| i);
    let (ba, bb) = (byte(a), byte(b));
    Spliced {
        value: format!("{}{insert}{}", &value[..ba], &value[bb..]),
        caret: a + insert.chars().count(),
    }
}

/// A press held this long (ms) on touch or pen opens the item menu.
pub const LONG_PRESS_MS: u64 = 500;
/// A finger that drifts further than this (px) is scrolling, and the long-press is canceled.
pub const LONG_PRESS_SLOP_PX: f32 = 10.0;

/// Did the pointer travel far enough to count as a drag or scroll?
pub fn long_press_moved(dx: f32, dy: f32) -> bool {
    dx.hypot(dy) > LONG_PRESS_SLOP_PX
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spliced(value: &str, caret: usize) -> Spliced {
        Spliced {
            value: value.into(),
            caret,
        }
    }

    #[test]
    fn long_press_thresholds() {
        assert_eq!(LONG_PRESS_MS, 500);
        assert!((LONG_PRESS_SLOP_PX - 10.0).abs() < f32::EPSILON);
        assert!(!long_press_moved(0.0, 0.0));
        assert!(!long_press_moved(6.0, 8.0));
        assert!(long_press_moved(7.0, 8.0));
        assert!(long_press_moved(0.0, -11.0));
    }

    #[test]
    fn selection_in_an_editable_field_enables_everything() {
        let on: Vec<_> = menu_items_for(CtxTargetState {
            editable: true,
            has_selection: true,
            secret: false,
        })
        .map(|i| (i.act, i.enabled))
        .into();
        assert_eq!(
            on,
            vec![
                (CtxAction::Cut, true),
                (CtxAction::Copy, true),
                (CtxAction::Paste, true),
                (CtxAction::SelectAll, true)
            ]
        );
    }

    #[test]
    fn no_selection_disables_cut_and_copy() {
        let e: Vec<bool> = menu_items_for(CtxTargetState {
            editable: true,
            has_selection: false,
            secret: false,
        })
        .map(|i| i.enabled)
        .into();
        assert_eq!(e, vec![false, false, true, true]);
    }

    #[test]
    fn a_password_field_never_enables_cut_or_copy() {
        let e: Vec<bool> = menu_items_for(CtxTargetState {
            editable: true,
            has_selection: true,
            secret: true,
        })
        .map(|i| i.enabled)
        .into();
        assert_eq!(e[..3], [false, false, true]);
    }

    #[test]
    fn selected_chat_text_gives_a_single_copy() {
        assert_eq!(
            readonly_menu_items_for(ReadonlyCtxState {
                in_code: false,
                has_selection: true,
                in_message: false
            }),
            vec![CtxItem {
                act: ReadonlyAct::Copy,
                label: "Copy",
                kbd: "Ctrl+C",
                enabled: true
            }]
        );
    }

    #[test]
    fn inside_a_code_block_without_selection_gives_copy_code_block() {
        assert_eq!(
            readonly_menu_items_for(ReadonlyCtxState {
                in_code: true,
                has_selection: false,
                in_message: false
            }),
            vec![CtxItem {
                act: ReadonlyAct::CopyCode,
                label: "Copy code block",
                kbd: "",
                enabled: true
            }]
        );
    }

    #[test]
    fn a_selection_inside_a_code_block_gives_both() {
        let acts: Vec<_> = readonly_menu_items_for(ReadonlyCtxState {
            in_code: true,
            has_selection: true,
            in_message: false,
        })
        .iter()
        .map(|i| i.act)
        .collect();
        assert_eq!(acts, vec![ReadonlyAct::Copy, ReadonlyAct::CopyCode]);
    }

    #[test]
    fn nothing_to_copy_is_empty_and_an_answer_offers_copy_answer() {
        assert_eq!(
            readonly_menu_items_for(ReadonlyCtxState {
                in_code: false,
                has_selection: false,
                in_message: false
            }),
            vec![]
        );
        assert_eq!(
            readonly_menu_items_for(ReadonlyCtxState {
                in_code: false,
                has_selection: false,
                in_message: true
            }),
            vec![CtxItem {
                act: ReadonlyAct::CopyMsg,
                label: "Copy answer",
                kbd: "",
                enabled: true
            }]
        );
        let acts: Vec<_> = readonly_menu_items_for(ReadonlyCtxState {
            in_code: true,
            has_selection: true,
            in_message: true,
        })
        .iter()
        .map(|i| i.act)
        .collect();
        assert_eq!(
            acts,
            vec![
                ReadonlyAct::Copy,
                ReadonlyAct::CopyCode,
                ReadonlyAct::CopyMsg
            ]
        );
    }

    #[test]
    fn splice_inserts_at_a_collapsed_caret() {
        assert_eq!(
            splice_text("hello world", 5, 5, ","),
            spliced("hello, world", 6)
        );
    }

    #[test]
    fn splice_replaces_a_selection() {
        assert_eq!(
            splice_text("hello world", 6, 11, "there"),
            spliced("hello there", 11)
        );
    }

    #[test]
    fn splice_deletes_a_selection() {
        assert_eq!(splice_text("hello world", 5, 11, ""), spliced("hello", 5));
    }

    #[test]
    fn splice_clamps_reversed_and_out_of_range_offsets() {
        assert_eq!(splice_text("abc", 2, 1, "X"), spliced("aXc", 2));
        assert_eq!(splice_text("abc", 0, 99, "X"), spliced("X", 1));
    }

    #[test]
    fn splice_empty_stays_sane() {
        assert_eq!(splice_text("", 0, 0, ""), spliced("", 0));
    }

    #[test]
    fn splice_counts_chars_not_bytes() {
        assert_eq!(splice_text("Zo\u{eb}!", 3, 4, "?"), spliced("Zo\u{eb}?", 4));
    }
}
