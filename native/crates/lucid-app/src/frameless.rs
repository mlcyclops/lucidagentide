// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Resizing a window without a frame by its edges, which Electron gives `frame: false` windows
//! and winit does not.

use eframe::egui::{Context, CursorIcon, Pos2, Rect, ResizeDirection, ViewportCommand};

/// How far inside the window an edge still catches the pointer.
const EDGE: f32 = 5.0;
/// A corner's reach along both of its edges.
const CORNER: f32 = 12.0;

/// The edge or corner of `window` under `at`.
fn edge_at(window: Rect, at: Pos2) -> Option<ResizeDirection> {
    use ResizeDirection as D;
    if !window.contains(at) || window.shrink(EDGE).contains(at) {
        return None;
    }
    let near = |a: f32, b: f32| (a - b).abs() <= CORNER;
    let (west, east) = (near(at.x, window.left()), near(at.x, window.right()));
    let (north, south) = (near(at.y, window.top()), near(at.y, window.bottom()));
    Some(match (north, south, west, east) {
        (true, _, true, _) => D::NorthWest,
        (true, _, _, true) => D::NorthEast,
        (_, true, true, _) => D::SouthWest,
        (_, true, _, true) => D::SouthEast,
        (true, ..) => D::North,
        (_, true, ..) => D::South,
        (_, _, true, _) => D::West,
        _ => D::East,
    })
}

/// Shows the resize cursor on the window's edges and hands a press there to the window manager.
/// macOS resizes borderless windows itself.
pub(crate) fn resize_edges(ctx: &Context) {
    if cfg!(target_os = "macos") {
        return;
    }
    let (at, pressed, fixed) = ctx.input(|i| {
        let v = i.viewport();
        let fixed = v.maximized == Some(true) || v.fullscreen == Some(true);
        (i.pointer.latest_pos(), i.pointer.primary_pressed(), fixed)
    });
    let Some(edge) = at
        .filter(|_| !fixed)
        .and_then(|at| edge_at(ctx.viewport_rect(), at))
    else {
        return;
    };
    ctx.set_cursor_icon(match edge {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
    });
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(edge));
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Pos2, Rect, ResizeDirection as D, pos2, vec2};

    use super::edge_at;

    #[test]
    fn only_the_rim_resizes_and_corners_win() {
        let w = Rect::from_min_size(Pos2::ZERO, vec2(1320.0, 860.0));
        for (at, want) in [
            (pos2(2.0, 400.0), Some(D::West)),
            (pos2(1318.0, 400.0), Some(D::East)),
            (pos2(700.0, 1.0), Some(D::North)),
            (pos2(700.0, 858.0), Some(D::South)),
            (pos2(3.0, 9.0), Some(D::NorthWest)),
            (pos2(1310.0, 857.0), Some(D::SouthEast)),
            // The close button and the rest of the window keep their presses.
            (pos2(1295.0, 20.0), None),
            (pos2(700.0, 400.0), None),
            (pos2(-1.0, 400.0), None),
        ] {
            assert_eq!(edge_at(w, at), want, "{at:?}");
        }
    }
}
