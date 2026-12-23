// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! An image too large for the memory left is a failed request, as the `RangeError` of a typed array is in
//! the TypeScript, not the end of the process. Each case runs in its own process under `ulimit -v`, which
//! only Linux enforces.
#![cfg(target_os = "linux")]
#![expect(clippy::unwrap_used, reason = "test helpers on small fixed inputs")]

use std::process::Command;

use lucid_design::export::resample_lanczos3;
use lucid_design::tiles::{PixelRect, TileStore};
use lucid_design::types::RasterData;

const CHILD: &str = "LUCID_DESIGN_MEMORY_LIMITED";

/// Runs `case` in a copy of this test binary that may map at most `limit_kib` KiB.
fn under_limit(name: &str, limit_kib: u32, case: fn() -> Option<String>) {
    if std::env::var_os(CHILD).is_some() {
        let error = case().unwrap();
        assert!(error.contains("not enough memory"), "{error}");
        return;
    }
    let script = format!("ulimit -v {limit_kib} && exec \"$0\" \"$@\"");
    let out = Command::new("sh")
        .args(["-c", &script])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", name, "--test-threads=1"])
        .env(CHILD, "1")
        .env("MALLOC_ARENA_MAX", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{}\n{stdout}{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn blank(width: u32, height: u32) -> RasterData {
    RasterData {
        width,
        height,
        rgba: vec![0; usize::try_from(u64::from(width) * u64::from(height) * 4).unwrap()],
    }
}

fn whole(w: u32, h: u32) -> PixelRect {
    PixelRect { x: 0, y: 0, w, h }
}

fn resize(width: u32, height: u32, w: u32, h: u32) -> Option<String> {
    let src = blank(width, height);
    resample_lanczos3(&src, w, h).err().map(|e| e.to_string())
}

#[test]
fn read_rect() {
    under_limit("read_rect", 700_000, || {
        let mut store = TileStore::new(1 << 20);
        let out = store.read_rect("a", 16_000, 16_000, whole(16_000, 16_000));
        out.err().map(|e| e.to_string())
    });
}

#[test]
fn read_mask_rect() {
    under_limit("read_mask_rect", 200_000, || {
        let mut store = TileStore::new(1 << 20);
        let out = store.read_mask_rect("a", 16_000, 16_000, whole(16_000, 16_000));
        out.err().map(|e| e.to_string())
    });
}

#[test]
fn resize_same_size_copy() {
    under_limit("resize_same_size_copy", 700_000, || {
        resize(10_000, 10_000, 10_000, 10_000)
    });
}

#[test]
fn resize_source_plane() {
    under_limit("resize_source_plane", 700_000, || {
        resize(8_000, 8_000, 1, 1)
    });
}

#[test]
fn resize_middle_plane() {
    under_limit("resize_middle_plane", 700_000, || {
        resize(1, 8_000, 16_000, 1)
    });
}

#[test]
fn resize_target() {
    under_limit("resize_target", 700_000, || resize(1, 1, 16_000, 16_000));
}
