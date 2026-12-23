// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where the thread stands: it follows new output until the reader scrolls up, and the two round
//! buttons at its lower right lead back down (`initChatFollow`, `updateJump`, `jumpDownOnePage` and
//! `jumpToEnd` in `desktop/renderer/app.ts`). The arithmetic is the kit's `scroll_jump`.

use egui::scroll_area::ScrollAreaOutput;
use egui::{Rect, ScrollArea, Ui, UiBuilder, pos2, vec2};
use lucid_ui_kit::look::{T, motion, reduced_motion};
use lucid_ui_kit::parts::{IconButton, IconButtonKind};
use lucid_ui_kit::widgets::scroll_jump::{
    JUMP_SHOW_PX, STICK_PX, ScrollMetrics, next_follow, page_down_target, should_show_jump,
};

/// `.jump-down`.
const SIZE: f32 = 34.0;
/// `JUMP_GAP_PX`: far enough apart that the one is not hit for the other.
const GAP: f32 = 16.0;
/// Between the lower button and the message box, and the window's edge.
const EDGE: f32 = 14.0;
/// One line of an answer: what a page down leaves in view.
const LINE: f32 = 28.0;

/// How the thread is scrolled between frames.
#[derive(Debug)]
pub(super) struct Follow {
    /// The newest line is kept in view.
    following: bool,
    /// Offset and height of the last frame.
    top: f32,
    height: f32,
    /// The offset to set in the next frame.
    set: Option<f32>,
    /// Where a page down is going.
    glide: Option<f32>,
    /// Nothing of this thread was shown yet.
    fresh: bool,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            following: true,
            top: 0.0,
            height: 0.0,
            set: None,
            glide: None,
            fresh: true,
        }
    }
}

impl Follow {
    /// `jumpToEnd`: to the newest message at once, and on with it from there.
    pub(super) fn to_end(&mut self) {
        self.following = true;
        self.glide = None;
    }

    /// Puts the offset of this frame into the thread's scroll area.
    pub(super) fn place(&self, area: ScrollArea) -> ScrollArea {
        match self.set {
            Some(y) => area.vertical_scroll_offset(y),
            None => area,
        }
    }

    /// Reads where the frame left the thread, decides where the next one puts it, and draws the
    /// buttons over the lower right of `all`.
    pub(super) fn after(&mut self, ui: &mut Ui, out: &ScrollAreaOutput<()>, all: Rect) {
        let view = out.inner_rect.height();
        let height = out.content_size.y;
        let end = (height - view).max(0.0);
        let top = out.state.offset.y.clamp(0.0, end);
        let m = ScrollMetrics::new(height, top, view);
        // A set offset the reader moved in the same frame is the reader's.
        let ours = self
            .set
            .take()
            .is_some_and(|y| (y.min(end) - top).abs() < 1.0);
        if (top - self.top).abs() > 0.5 {
            // Content that got shorter pulls the offset up by itself.
            let reader = !ours && height >= self.height - 0.5;
            self.following = next_follow(self.following, self.top, m, reader, STICK_PX);
            if reader {
                self.glide = None;
            }
        }
        (self.top, self.height) = (top, height);

        let shown = should_show_jump(m, JUMP_SHOW_PX) && !(self.following && self.glide.is_none());
        if let Some(pressed) = buttons(ui, all, shown) {
            match pressed {
                Jump::End => self.to_end(),
                Jump::Page if reduced_motion(ui.ctx()) => {
                    self.set = Some(page_down_target(m, LINE, 80.0).min(end));
                }
                Jump::Page => self.glide = Some(page_down_target(m, LINE, 80.0).min(end)),
            }
        }

        if let Some(to) = self.glide {
            let dt = ui.input(|i| i.stable_dt).min(0.05);
            let y = top + (to - top) * (1.0 - (-14.0 * dt).exp());
            let there = (to - y).abs() < 1.0;
            self.set = Some(if there { to } else { y });
            if there {
                self.glide = None;
            }
        } else if self.following && end - top > 0.5 {
            self.set = Some(end);
            if self.fresh {
                ui.ctx()
                    .request_discard("a thread opens on its newest message");
            }
        }
        self.fresh = false;
        if self.set.is_some() {
            ui.ctx().request_repaint();
        }
    }
}

enum Jump {
    Page,
    End,
}

/// The page button above the one that runs to the end. They fade in 6px from below.
fn buttons(ui: &mut Ui, all: Rect, shown: bool) -> Option<Jump> {
    let id = ui.scope_id().with("chat-jump");
    let on = ui
        .ctx()
        .animate_bool_with_time(id, shown, motion(ui.ctx(), T));
    if on <= 0.0 {
        return None;
    }
    let mut button = |icon: &str, tip: &str, bottom: f32| {
        let right = all.right() - EDGE;
        let at = Rect::from_min_size(pos2(right - SIZE, bottom - SIZE), vec2(SIZE, SIZE))
            .translate(vec2(0.0, 6.0 * (1.0 - on)));
        let mut ui = ui.new_child(UiBuilder::new().max_rect(at).id_salt(icon));
        ui.multiply_opacity(on);
        // On its way out it takes no press (`pointer-events: none`).
        ui.add_enabled_ui(shown, |ui| {
            ui.add(IconButton::new(icon, tip).kind(IconButtonKind::Jump))
                .clicked()
        })
        .inner
    };
    let bottom = all.bottom() - EDGE;
    let page = button("chevronDown", "Scroll down one page", bottom - SIZE - GAP);
    let end = button("chevronsDown", "Scroll to the newest message", bottom);
    if end {
        Some(Jump::End)
    } else {
        page.then_some(Jump::Page)
    }
}
