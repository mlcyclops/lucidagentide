// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where each area opens: `docs/parity/visual/places.md` as code.

use egui::{Rect, Vec2, pos2, vec2};

use super::titlebar;
use crate::areas::AreaId;

/// The place and form an area has in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// The conversation in the center, always there.
    Chat,
    /// The sessions sidebar.
    Sidebar,
    /// A column beside the chat; one at a time, in the inspector's place.
    Side,
    /// Floats over the chat and stays while other places open.
    Dock,
    /// In the center, instead of the conversation.
    Center,
    /// Everything under the title bar.
    Full,
    /// Slides over the chat from the right edge.
    Drawer,
    /// Over the dimmed window.
    Dialog,
}

/// The form of `id`.
pub(super) fn form(id: AreaId) -> Form {
    match id {
        AreaId::Chat | AreaId::Shell => Form::Chat,
        AreaId::RepoGit => Form::Sidebar,
        AreaId::KnowledgeFlat
        | AreaId::Preview
        | AreaId::AgentBuilder
        | AreaId::Remote
        | AreaId::Meetings
        | AreaId::Creator => Form::Side,
        AreaId::Fleet => Form::Dock,
        // ponytail: Ask Lucid docks inside the center; over the whole window it needs its area to
        // answer `floating_rect`. The Editor's page only says how a snippet gets there.
        AreaId::AskLucid | AreaId::Ide => Form::Center,
        AreaId::Orbit | AreaId::Kgw | AreaId::Viz => Form::Full,
        AreaId::SkillsPlugins => Form::Drawer,
        AreaId::Settings
        | AreaId::Providers
        | AreaId::Vault
        | AreaId::Jobs
        | AreaId::Reports
        | AreaId::Design
        | AreaId::Mascot
        | AreaId::Onboarding => Form::Dialog,
    }
}

/// Least room a side panel leaves for the chat (`--chat-reserve` less the rail).
const CHAT_KEEP: f32 = 526.0;

/// Width of side panel `id` in a window `window` wide, with `room` between the rail (and an open
/// sidebar) and the window's right edge.
pub(super) fn side_width(id: AreaId, window: f32, room: f32) -> f32 {
    match id {
        // `min(760px, 50vw)`, never over half the window.
        AreaId::Preview => (window * 0.5).min(760.0),
        AreaId::Remote => (window * 0.7).min(960.0).min((room - CHAT_KEEP).max(360.0)),
        AreaId::Creator => (window * 0.46).min(540.0),
        // `min(520px, 40vw)`.
        AreaId::Meetings => (window * 0.4).min(520.0),
        // `min(900px, 70vw)`, at most what leaves the chat its floor.
        _ => (window * 0.7).min(900.0).min((room - CHAT_KEEP).max(360.0)),
    }
}

/// Size of dialog `id` in a window of `window`.
pub(super) fn dialog_size(id: AreaId, window: Vec2) -> Vec2 {
    let (w, share, h) = match id {
        // `min(1100px, 94vw)` by `min(760px, 100vh - 64px)`.
        AreaId::Settings => (1100.0, 0.94, (window.y - 64.0).min(760.0)),
        // `.modal.provhub`: 680 wide, at most 86vh.
        AreaId::Providers => (680.0, 0.92, window.y * 0.86),
        AreaId::Vault => (720.0, 0.92, window.y * 0.86),
        AreaId::Jobs => (760.0, 0.94, window.y * 0.86),
        // `.reports-modal`: 94vw by 90vh.
        AreaId::Reports => (f32::INFINITY, 0.94, window.y * 0.9),
        _ => (440.0, 0.90, 240.0),
    };
    vec2((window.x * share).min(w), h)
}

/// The Fleet dock's first place (`fleetFallback`, `fleet_grid.ts:321`), clamped as
/// `clampToViewport` does.
pub(super) fn fleet_dock(window: Rect) -> Rect {
    let vp = window.size();
    clamp_dock(
        Rect::from_min_size(
            window.min
                + vec2(
                    vp.x - (vp.x - 24.0).clamp(320.0, 760.0) - 16.0,
                    vp.y - 540.0,
                ),
            vec2((vp.x - 24.0).clamp(320.0, 760.0), 480.0),
        ),
        window,
    )
}

/// `DOCK_MIN_W`, `DOCK_MIN_H` and `MARGIN` of `share_dock.ts`.
pub(crate) const DOCK_MIN: Vec2 = vec2(296.0, 200.0);
const DOCK_MARGIN: f32 = 12.0;

/// Keeps a dock inside `window` and under the title bar, which it must never cover.
pub(crate) fn clamp_dock(dock: Rect, window: Rect) -> Rect {
    let free = Rect::from_min_max(
        window.min + vec2(DOCK_MARGIN, titlebar::HEIGHT + DOCK_MARGIN),
        window.max - vec2(DOCK_MARGIN, DOCK_MARGIN),
    );
    let size = dock
        .size()
        .min(free.size().max(DOCK_MIN))
        .max(DOCK_MIN)
        .round();
    let min = pos2(
        dock.left().min(free.right() - size.x).max(free.left()),
        dock.top().min(free.bottom() - size.y).max(free.top()),
    );
    Rect::from_min_size(min.round(), size)
}

/// How close an edge must come to snap (`SNAP_PX`).
const SNAP: f32 = 40.0;

/// Where a dragged dock lands (`snapDecision`): flush right, beside the rail, or where it is.
pub(crate) fn snap_dock(dock: Rect, window: Rect, rail: f32) -> Rect {
    let d = clamp_dock(dock, window);
    if d.right() >= window.right() - SNAP {
        clamp_dock(
            d.translate(vec2(window.right() - DOCK_MARGIN - d.right(), 0.0)),
            window,
        )
    } else if d.left() <= rail + SNAP {
        clamp_dock(
            d.translate(vec2(rail + DOCK_MARGIN - d.left(), 0.0)),
            window,
        )
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h))
    }

    /// The first place of `share_dock.ts` and `fleet_grid.ts` at 1440 x 900 and in the least window.
    #[test]
    fn fleet_opens_bottom_right_and_never_covers_the_title_bar() {
        let d = fleet_dock(window(1440.0, 900.0));
        assert_eq!(d.min, pos2(664.0, 360.0));
        assert_eq!(d.size(), vec2(760.0, 480.0));
        let d = fleet_dock(window(940.0, 600.0));
        assert_eq!(d.min, pos2(164.0, 60.0));
        assert_eq!(d.size(), vec2(760.0, 480.0));
        let up = clamp_dock(d.translate(vec2(0.0, -500.0)), window(940.0, 600.0));
        assert_eq!(up.top(), 52.0);
    }

    #[test]
    fn a_dock_near_an_edge_snaps_to_it() {
        let w = window(1440.0, 900.0);
        let d = Rect::from_min_size(pos2(650.0, 300.0), vec2(760.0, 480.0));
        assert_eq!(snap_dock(d, w, 54.0).right(), 1428.0);
        let left = d.translate(vec2(-570.0, 0.0));
        assert_eq!(snap_dock(left, w, 54.0).left(), 66.0);
        let free = d.translate(vec2(-200.0, 0.0));
        assert_eq!(snap_dock(free, w, 54.0), free);
    }

    #[test]
    fn side_panels_leave_the_chat_its_floor() {
        // 1440 wide, sidebar closed: 1440 - 580.
        assert_eq!(side_width(AreaId::KnowledgeFlat, 1440.0, 1386.0), 860.0);
        assert_eq!(side_width(AreaId::KnowledgeFlat, 940.0, 886.0), 360.0);
        assert_eq!(side_width(AreaId::Preview, 1440.0, 1386.0), 720.0);
        assert_eq!(side_width(AreaId::Preview, 1920.0, 1866.0), 760.0);
    }

    #[test]
    fn settings_is_as_large_as_the_original() {
        assert_eq!(
            dialog_size(AreaId::Settings, vec2(1440.0, 900.0)),
            vec2(1100.0, 760.0)
        );
        assert_eq!(
            dialog_size(AreaId::Settings, vec2(1000.0, 600.0)),
            vec2(940.0, 536.0)
        );
    }
}
