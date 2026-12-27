// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Saved window bounds (`desktop/admin_window.ts` `adminBounds`, `desktop/main.ts` `createAdminWindow` save). Only the
//! Remote Spokes admin window persists bounds; the main window opens at its fixed default size in the TS app too.
//! Same file (`<userData>/remote-spokes-admin-window.json`) and JSON shape (`{"x","y","width","height"}`).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{js_whole, whole_to_i64};

/// The admin window's title.
pub const ADMIN_WINDOW_TITLE: &str = "Remote Agents admin";
/// The admin window's own in-memory session partition.
pub const ADMIN_PARTITION: &str = "lucid-remote-spokes-admin";
/// Bounds file name under userData.
pub const ADMIN_BOUNDS_FILE: &str = "remote-spokes-admin-window.json";
/// Default size, `(width, height)`.
pub const ADMIN_DEFAULT_SIZE: (u32, u32) = (1280, 860);
/// Minimum size, `(width, height)`.
pub const ADMIN_MIN_SIZE: (u32, u32) = (720, 480);
/// Largest saved width or height read back.
const MAX_SIDE: f64 = 20_000.0;

/// Window bounds. No position: the OS places the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// Left edge, with `y`, or `None` for OS placement.
    pub position: Option<(i32, i32)>,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// A display's work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenArea {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width.
    pub width: i32,
    /// Height.
    pub height: i32,
}

/// `<user_data>/remote-spokes-admin-window.json`.
pub fn admin_bounds_path(user_data: &Path) -> PathBuf {
    user_data.join(ADMIN_BOUNDS_FILE)
}

/// Read the saved bounds. A bad file, a size under the minimum or over 20000, or a position off every screen falls
/// back to the default size (and the OS's placement).
pub fn admin_bounds(text: Option<&str>, screens: &[ScreenArea]) -> Bounds {
    let fallback = Bounds {
        position: None,
        width: ADMIN_DEFAULT_SIZE.0,
        height: ADMIN_DEFAULT_SIZE.1,
    };
    let Some(Value::Object(raw)) = text
        .filter(|t| !t.is_empty())
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
    else {
        return fallback;
    };
    let (Some(w), Some(h)) = (js_whole(raw.get("width")), js_whole(raw.get("height"))) else {
        return fallback;
    };
    if w < f64::from(ADMIN_MIN_SIZE.0)
        || h < f64::from(ADMIN_MIN_SIZE.1)
        || w > MAX_SIDE
        || h > MAX_SIDE
    {
        return fallback;
    }
    let (width, height) = (side(w), side(h));
    let (Some(x), Some(y)) = (js_whole(raw.get("x")), js_whole(raw.get("y"))) else {
        return Bounds {
            position: None,
            width,
            height,
        };
    };
    // The title bar must land on a screen, or a window saved on an unplugged monitor would open where no one sees it.
    let on_screen = screens.iter().any(|s| {
        let (sx, sy, sw, sh) = (
            f64::from(s.x),
            f64::from(s.y),
            f64::from(s.width),
            f64::from(s.height),
        );
        x + w > sx + 40.0 && x < sx + sw - 40.0 && y >= sy && y < sy + sh - 40.0
    });
    // On a screen means inside an i32 work area, so both convert.
    let position = on_screen
        .then(|| {
            i32::try_from(whole_to_i64(x))
                .ok()
                .zip(i32::try_from(whole_to_i64(y)).ok())
        })
        .flatten();
    Bounds {
        position,
        width,
        height,
    }
}

fn side(v: f64) -> u32 {
    u32::try_from(whole_to_i64(v)).unwrap_or(0)
}

/// The file text the window writes on resize, move and close: `JSON.stringify(getBounds())`.
pub fn bounds_json(x: i32, y: i32, width: u32, height: u32) -> String {
    format!(r#"{{"x":{x},"y":{y},"width":{width},"height":{height}}}"#)
}

/// Whether the window's bounds are saved now: never while minimized, maximized or full screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum WindowState {
    /// A normal window: its bounds are saved.
    Normal,
    /// Minimized: not saved.
    Minimized,
    /// Maximized: not saved.
    Maximized,
    /// Full screen: not saved.
    FullScreen,
}

/// Save the bounds best-effort (TS ignores a failed write: the default size next time). Returns whether it wrote.
pub fn save_admin_bounds(
    user_data: &Path,
    state: WindowState,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> bool {
    state == WindowState::Normal
        && std::fs::write(
            admin_bounds_path(user_data),
            bounds_json(x, y, width, height),
        )
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_json(b: Bounds) -> Value {
        let mut m = serde_json::Map::new();
        if let Some((x, y)) = b.position {
            m.insert("x".into(), x.into());
            m.insert("y".into(), y.into());
        }
        m.insert("width".into(), b.width.into());
        m.insert("height".into(), b.height.into());
        Value::Object(m)
    }

    #[test]
    fn golden_admin_bounds() {
        let f: Value = serde_json::from_str(include_str!(
            "../../../../fixtures/lucid-shell/os/admin_bounds.json"
        ))
        .expect("fixture");
        let screens: Vec<ScreenArea> = f["screens"]
            .as_array()
            .expect("screens")
            .iter()
            .map(|s| {
                let g = |k: &str| i32::try_from(s[k].as_i64().expect("int")).expect("i32");
                ScreenArea {
                    x: g("x"),
                    y: g("y"),
                    width: g("width"),
                    height: g("height"),
                }
            })
            .collect();
        for c in f["cases"].as_array().expect("cases") {
            let text = c["text"].as_str();
            let got = to_json(admin_bounds(text, &screens));
            // JSON key order differs between {x,y,width,height} and a fallback; compare as maps.
            assert_eq!(
                got.as_object()
                    .map(|m| m.iter().collect::<std::collections::BTreeMap<_, _>>()),
                c["bounds"].as_object().map(|m| m.iter().collect()),
                "{text:?}"
            );
        }
    }

    // admin_window.test.ts "a saved size and position on a screen come back"
    #[test]
    fn save_and_read_back() {
        let dir = crate::os::test_dir::TempDir::new();
        assert!(save_admin_bounds(
            &dir.0,
            WindowState::Normal,
            10,
            20,
            1000,
            700
        ));
        assert!(!save_admin_bounds(
            &dir.0,
            WindowState::Maximized,
            0,
            0,
            800,
            600
        ));
        let text = std::fs::read_to_string(admin_bounds_path(&dir.0)).expect("saved");
        let screen = ScreenArea {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };
        assert_eq!(
            admin_bounds(Some(&text), &[screen]),
            Bounds {
                position: Some((10, 20)),
                width: 1000,
                height: 700
            }
        );
    }
}
