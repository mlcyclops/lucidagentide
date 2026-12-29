// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `harness/creator/design/tiles.test.ts`.
#![expect(
    clippy::as_conversions,
    clippy::unwrap_used,
    reason = "test helpers on small fixed inputs"
)]

use std::sync::{Arc, Mutex};

use lucid_design::tiles::{PixelRect, TILE, TileError, TileStore};
use lucid_design::types::{MaskData, RasterData};

const RGBA_TILE: usize = TILE as usize * TILE as usize * 4;
const MASK_TILE: usize = TILE as usize * TILE as usize;

fn pattern(w: u32, h: u32) -> RasterData {
    let rgba = (0..w * h)
        .flat_map(|i| [i % 251, (i * 7) % 253, (i * 13) % 255, 1 + (i % 255)])
        .map(|v| u8::try_from(v).unwrap())
        .collect();
    RasterData {
        width: w,
        height: h,
        rgba,
    }
}

fn rect(x: i32, y: i32, w: u32, h: u32) -> PixelRect {
    PixelRect { x, y, w, h }
}

fn count(store: &TileStore, key: &str) -> usize {
    store.tiles_of(key).count()
}

#[test]
fn round_trip_across_tile_boundaries_with_an_offset() {
    let mut store = TileStore::new(64 * RGBA_TILE);
    let src = pattern(300, 10);
    store.write_raster("L1", &src, 200, 250).unwrap();
    assert_eq!(
        store.tiles_of("L1").collect::<Vec<_>>(),
        [(0, 0), (1, 0), (0, 1), (1, 1)]
    );
    assert_eq!(store.bytes(), 4 * RGBA_TILE);
    let back = store
        .read_rect("L1", 600, 600, rect(200, 250, 300, 10))
        .unwrap();
    assert_eq!(back, src);
}

#[test]
fn a_shifted_read_sees_transparent_pixels_outside_the_blit_and_the_layer() {
    let mut store = TileStore::new(64 * RGBA_TILE);
    let src = pattern(20, 2);
    store.write_raster("L1", &src, 10, 0).unwrap();
    let r = store.read_rect("L1", 25, 2, rect(5, 0, 30, 2)).unwrap();
    for y in 0..2 {
        for x in 0..30 {
            let lx = x + 5;
            let got = &r.rgba[(y * 30 + x) * 4..][..4];
            if (10..25).contains(&lx) {
                assert_eq!(got, &src.rgba[(y * 20 + (lx - 10)) * 4..][..4]);
            } else {
                assert_eq!(got, [0; 4]);
            }
        }
    }
}

#[test]
fn negative_offsets_clip() {
    let mut store = TileStore::new(64 * RGBA_TILE);
    let src = pattern(4, 4);
    store.write_raster("L1", &src, -2, -3).unwrap();
    let r = store.read_rect("L1", 10, 10, rect(0, 0, 2, 1)).unwrap();
    assert_eq!(r.rgba[..4], src.rgba[(3 * 4 + 2) * 4..][..4]);
}

#[test]
fn missing_tiles_and_unknown_keys_read_transparent() {
    let mut store = TileStore::new(64 * RGBA_TILE);
    let r = store
        .read_rect("nope", 1000, 1000, rect(100, 300, 400, 3))
        .unwrap();
    assert!(r.rgba.iter().all(|&v| v == 0));
}

/// Fractions and negative sizes cannot be written as a `PixelRect`; the size limits remain.
#[test]
fn refuses_oversized_rects() {
    let mut store = TileStore::new(RGBA_TILE);
    for r in [rect(0, 0, 65_535, 65_535), rect(0, 0, 65_536, 1)] {
        assert!(store.read_rect("a", 10, 10, r).is_err());
        assert!(store.read_mask_rect("a", 10, 10, r).is_err());
    }
}

#[test]
fn overflow_is_a_budget_error_and_leaves_the_store_unchanged() {
    let mut store = TileStore::new(2 * RGBA_TILE);
    store.set("a", 0, 0, vec![0; RGBA_TILE]).unwrap();
    store.set("a", 1, 0, vec![0; RGBA_TILE]).unwrap();
    assert_eq!(
        store.set("a", 2, 0, vec![0; RGBA_TILE]),
        Err(TileError::Budget {
            needed: 3 * RGBA_TILE,
            budget: 2 * RGBA_TILE
        })
    );
    assert_eq!(store.bytes(), 2 * RGBA_TILE);
    assert_eq!(store.get("a", 2, 0), Ok(None));
    assert_eq!(count(&store, "a"), 2);
}

#[test]
fn write_raster_over_budget_fails_before_writing_any_tile() {
    let mut store = TileStore::new(RGBA_TILE);
    let e = store.write_raster("a", &pattern(300, 1), 0, 0);
    assert!(matches!(e, Err(TileError::Budget { .. })), "{e:?}");
    assert_eq!(store.bytes(), 0);
    assert_eq!(store.keys().count(), 0);
}

#[test]
fn replacing_a_tile_accounts_the_size_delta() {
    let mut store = TileStore::new(RGBA_TILE);
    store.set("a", 0, 0, vec![0; MASK_TILE]).unwrap();
    store.set("a", 0, 0, vec![0; RGBA_TILE]).unwrap();
    assert_eq!(store.bytes(), RGBA_TILE);
    store.set("a", 0, 0, vec![0; MASK_TILE]).unwrap();
    assert_eq!(store.bytes(), MASK_TILE);
}

fn record_evictions(store: &mut TileStore) -> Arc<Mutex<Vec<String>>> {
    let evicted = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&evicted);
    store.set_on_evict(move |key, tx, ty, data| {
        assert_eq!(data.len() % MASK_TILE, 0, "a whole tile is handed out");
        log.lock().unwrap().push(format!("{key}:{tx},{ty}"));
    });
    evicted
}

#[test]
fn eviction_is_least_recently_used_first_and_never_the_tile_being_set() {
    let mut store = TileStore::new(3 * RGBA_TILE);
    let evicted = record_evictions(&mut store);
    for (key, tx) in [("a", 0), ("b", 1), ("c", 2)] {
        store.set(key, tx, 0, vec![0; RGBA_TILE]).unwrap();
    }
    store.get("a", 0, 0).unwrap(); // a is now most recent
    store.set("d", 3, 0, vec![0; RGBA_TILE]).unwrap();
    assert_eq!(*evicted.lock().unwrap(), ["b:1,0"]);
    store.set("e", 4, 0, vec![0; RGBA_TILE]).unwrap();
    assert_eq!(*evicted.lock().unwrap(), ["b:1,0", "c:2,0"]);
    // Replacing an existing tile with the same size needs no eviction.
    store.set("e", 4, 0, vec![0; RGBA_TILE]).unwrap();
    assert_eq!(evicted.lock().unwrap().len(), 2);
    assert_eq!(store.bytes(), 3 * RGBA_TILE);
    assert_eq!(store.get("b", 1, 0), Ok(None));
    assert!(store.get("a", 0, 0).unwrap().is_some());
}

#[test]
fn a_tile_larger_than_the_budget_fails_even_with_eviction() {
    let mut store = TileStore::new(MASK_TILE);
    let evicted = record_evictions(&mut store);
    store.set("m", 0, 0, vec![0; MASK_TILE]).unwrap();
    let e = store.set("x", 1, 0, vec![0; RGBA_TILE]);
    assert!(matches!(e, Err(TileError::Budget { .. })), "{e:?}");
    assert!(evicted.lock().unwrap().is_empty());
    assert_eq!(store.bytes(), MASK_TILE);
}

#[test]
fn delete_tile_and_delete_keep_byte_accounting_exact() {
    let mut store = TileStore::new(10 * RGBA_TILE);
    store.set("a", 0, 0, vec![0; RGBA_TILE]).unwrap();
    store.set("a", 0, 1, vec![0; RGBA_TILE]).unwrap();
    store.set("mask:m", 0, 0, vec![0; MASK_TILE]).unwrap();
    assert_eq!(store.bytes(), 2 * RGBA_TILE + MASK_TILE);
    store.delete_tile("a", 0, 1).unwrap();
    assert_eq!(store.bytes(), RGBA_TILE + MASK_TILE);
    store.delete_tile("a", 5, 5).unwrap();
    assert_eq!(store.bytes(), RGBA_TILE + MASK_TILE);
    store.delete("a");
    assert_eq!(store.bytes(), MASK_TILE);
    assert_eq!(store.keys().collect::<Vec<_>>(), ["mask:m"]);
    store.delete("mask:m");
    assert_eq!(store.bytes(), 0);
    assert_eq!(store.keys().count(), 0);
}

#[test]
fn rejects_bad_tile_sizes_and_coordinates() {
    let mut store = TileStore::new(10 * RGBA_TILE);
    assert!(store.set("a", 0, 0, vec![0; 100]).is_err());
    assert!(store.set("a", 256, 0, vec![0; RGBA_TILE]).is_err());
    assert!(store.set("a", 0, 256, vec![0; RGBA_TILE]).is_err());
    assert!(store.set("", 0, 0, vec![0; RGBA_TILE]).is_err());
    assert!(store.get("a", 256, 0).is_err());
    assert_eq!(store.bytes(), 0);
}

#[test]
fn mask_round_trip_across_a_tile_boundary() {
    let mut store = TileStore::new(10 * RGBA_TILE);
    let mask = MaskData {
        width: 300,
        height: 3,
        alpha: (0..900_u32).map(|i| (i * 31).to_le_bytes()[0]).collect(),
    };
    store.write_mask("mask:m1", &mask, 250, 0).unwrap();
    assert_eq!(store.bytes(), 3 * MASK_TILE);
    let back = store
        .read_mask_rect("mask:m1", 1000, 10, rect(250, 0, 300, 3))
        .unwrap();
    assert_eq!(back, mask);
    let before = store
        .read_mask_rect("mask:m1", 1000, 10, rect(240, 0, 10, 3))
        .unwrap();
    assert!(before.alpha.iter().all(|&v| v == 0));
}

#[test]
fn rgba_and_mask_tiles_under_one_key_do_not_mix() {
    let mut store = TileStore::new(10 * RGBA_TILE);
    let mask = MaskData {
        width: 2,
        height: 2,
        alpha: vec![9; 4],
    };
    store.write_mask("k", &mask, 0, 0).unwrap();
    assert!(store.read_rect("k", 10, 10, rect(0, 0, 2, 2)).is_err());
    assert!(store.write_raster("k", &pattern(2, 2), 0, 0).is_err());
}

#[test]
fn refuses_planes_whose_buffer_does_not_match() {
    let mut store = TileStore::new(10 * RGBA_TILE);
    let mut short = pattern(2, 2);
    short.rgba.pop();
    assert!(store.write_raster("a", &short, 0, 0).is_err());
    let wide = MaskData {
        width: 65_536,
        height: 0,
        alpha: Vec::new(),
    };
    assert!(store.write_mask("a", &wide, 0, 0).is_err());
    assert_eq!(store.bytes(), 0);
}
