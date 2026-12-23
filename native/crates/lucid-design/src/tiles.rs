// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Budgeted 256x256 tile storage for layer pixels and masks (`tiles.ts`).
//!
//! A layer's pixels are split into [`TILE`] x [`TILE`] tiles keyed by layer id (RGBA) or `mask:<id>` (one
//! channel of coverage). The store holds one byte budget and one LRU order over every tile. Over budget it
//! evicts the least recently used tiles to the eviction handler, or, with none, refuses and stays
//! unchanged. Missing tiles read as transparent / zero coverage.

use std::collections::BTreeMap;
use std::fmt;

use crate::limits::{MAX_RASTER_PIXELS, MAX_SIDE};
use crate::types::{MaskData, RasterData};
use crate::util::{index, try_filled};

/// Side of a tile in pixels.
pub const TILE: u32 = 256;
/// Tiles per side needed to cover a `MAX_SIDE` layer.
pub const TILES_PER_SIDE: u32 = (MAX_SIDE + 1).div_ceil(TILE);
/// First pixel coordinate past the addressable tile grid.
const PIXEL_LIMIT: i64 = 65_536;
const MASK_TILE_BYTES: usize = 65_536;
const RGBA_TILE_BYTES: usize = MASK_TILE_BYTES * 4;
const TILE_ROW: usize = 256;

/// Why a tile operation was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TileError {
    /// The bytes do not fit and nothing may be evicted (`DesignBudgetError`).
    #[error("design tile budget exceeded: need {needed} bytes, budget {budget} bytes")]
    Budget {
        /// Bytes the store would hold.
        needed: usize,
        /// Bytes it may hold.
        budget: usize,
    },
    /// Past [`TILES_PER_SIDE`].
    #[error("tile coordinate out of range: {tx},{ty}")]
    Coordinate {
        /// Column.
        tx: u32,
        /// Row.
        ty: u32,
    },
    /// Tiles are keyed by a layer or mask name.
    #[error("tile key must be a non-empty string")]
    EmptyKey,
    /// Neither an RGBA nor a mask tile.
    #[error("tile data must be {RGBA_TILE_BYTES} (RGBA) or {MASK_TILE_BYTES} (mask) bytes")]
    Size,
    /// An RGBA tile where a mask is read, or the other way round.
    #[error("tile {key} {tx},{ty} has the wrong channel count")]
    Channels {
        /// Layer or mask key.
        key: String,
        /// Column.
        tx: u32,
        /// Row.
        ty: u32,
    },
    /// A raster, mask or rect larger than the Design limits.
    #[error("{0} dimensions out of range")]
    Dimensions(&'static str),
    /// A buffer that does not match its stated width and height.
    #[error("{0} buffer length does not match its dimensions")]
    Length(&'static str),
    /// The machine cannot hold the image that was asked for.
    #[error("not enough memory for the image")]
    Memory,
}

/// A rectangle in whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    /// Left.
    pub x: i32,
    /// Top.
    pub y: i32,
    /// Width.
    pub w: u32,
    /// Height.
    pub h: u32,
}

/// Row then column, so iteration is row-major.
type At = (u32, u32);

const _: () = assert!(
    TILE == 256 && TILES_PER_SIDE == 256,
    "PIXEL_LIMIT, MASK_TILE_BYTES and TILE_ROW follow TILE"
);

struct Entry {
    data: Vec<u8>,
    used_at: u64,
}

type Evict = Box<dyn FnMut(&str, u32, u32, Vec<u8>) + Send>;

/// See the module docs.
pub struct TileStore {
    budget: usize,
    used: usize,
    clock: u64,
    by_key: BTreeMap<String, BTreeMap<At, Entry>>,
    /// Oldest use first.
    lru: BTreeMap<u64, (String, At)>,
    on_evict: Option<Evict>,
}

impl fmt::Debug for TileStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TileStore")
            .field("budget", &self.budget)
            .field("used", &self.used)
            .field("tiles", &self.lru.len())
            .field("evicts", &self.on_evict.is_some())
            .finish_non_exhaustive()
    }
}

fn position(tx: u32, ty: u32) -> Result<At, TileError> {
    if tx >= TILES_PER_SIDE || ty >= TILES_PER_SIDE {
        return Err(TileError::Coordinate { tx, ty });
    }
    Ok((ty, tx))
}

/// Bytes of a plane of `channels` bytes a pixel, refused past the limits.
fn plane_len(
    width: u32,
    height: u32,
    channels: usize,
    what: &'static str,
) -> Result<usize, TileError> {
    let pixels = u64::from(width) * u64::from(height);
    if width > MAX_SIDE || height > MAX_SIDE || pixels > MAX_RASTER_PIXELS {
        return Err(TileError::Dimensions(what));
    }
    usize::try_from(pixels)
        .ok()
        .and_then(|p| p.checked_mul(channels))
        .ok_or(TileError::Dimensions(what))
}

/// The part of one tile that a region covers.
struct Span {
    tx: u32,
    ty: u32,
    /// Rows covered, and the byte offset of the first in the tile and in the other plane.
    rows: usize,
    tile_at: usize,
    plane_at: usize,
    /// Bytes a row.
    run: usize,
}

/// The tiles under `x0..x1` x `y0..y1` (layer pixels, inside the grid), with where each row run sits in
/// the tile and in a `stride`-pixel-wide plane whose origin is at (`ox`, `oy`).
fn spans(
    [x0, y0, x1, y1]: [i64; 4],
    (ox, oy): (i64, i64),
    stride: u32,
    channels: usize,
) -> impl Iterator<Item = Span> {
    let side = i64::from(TILE);
    let empty = x0 >= x1 || y0 >= y1;
    let cols = if empty {
        0..0
    } else {
        x0 / side..(x1 - 1) / side + 1
    };
    let rows = if empty {
        0..0
    } else {
        y0 / side..(y1 - 1) / side + 1
    };
    rows.flat_map(move |ty| {
        cols.clone().map(move |tx| {
            let (left, top) = (x0.max(tx * side), y0.max(ty * side));
            let (right, bottom) = (x1.min((tx + 1) * side), y1.min((ty + 1) * side));
            Span {
                tx: u32::try_from(tx).expect("inside the grid"),
                ty: u32::try_from(ty).expect("inside the grid"),
                rows: index(bottom - top),
                tile_at: index((top - ty * side) * side + left - tx * side) * channels,
                plane_at: index((top - oy) * i64::from(stride) + left - ox) * channels,
                run: index(right - left) * channels,
            }
        })
    })
}

impl TileStore {
    /// An empty store holding at most `budget` bytes.
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            clock: 0,
            by_key: BTreeMap::new(),
            lru: BTreeMap::new(),
            on_evict: None,
        }
    }

    /// Sets the handler that receives each tile evicted to make room, least recently used first. Without
    /// one, overflow is [`TileError::Budget`].
    pub fn set_on_evict(&mut self, f: impl FnMut(&str, u32, u32, Vec<u8>) + Send + 'static) {
        self.on_evict = Some(Box::new(f));
    }

    /// The byte budget.
    pub const fn budget(&self) -> usize {
        self.budget
    }

    /// Bytes held.
    pub const fn bytes(&self) -> usize {
        self.used
    }

    /// Keys holding at least one tile, sorted.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.by_key.keys().map(String::as_str)
    }

    /// `(tx, ty)` of every tile of `key`, row by row.
    pub fn tiles_of(&self, key: &str) -> impl Iterator<Item = (u32, u32)> {
        self.by_key
            .get(key)
            .into_iter()
            .flat_map(|tiles| tiles.keys().map(|&(ty, tx)| (tx, ty)))
    }

    /// Whether the tile exists, without touching the LRU order.
    ///
    /// # Errors
    ///
    /// [`TileError::Coordinate`].
    pub fn has(&self, key: &str, tx: u32, ty: u32) -> Result<bool, TileError> {
        let at = position(tx, ty)?;
        Ok(self.by_key.get(key).is_some_and(|t| t.contains_key(&at)))
    }

    /// The tile, now the most recently used.
    ///
    /// # Errors
    ///
    /// [`TileError::Coordinate`].
    pub fn get(&mut self, key: &str, tx: u32, ty: u32) -> Result<Option<&[u8]>, TileError> {
        let at = position(tx, ty)?;
        Ok(self.touch(key, at).map(|d| d.as_slice()))
    }

    fn touch(&mut self, key: &str, at: At) -> Option<&mut Vec<u8>> {
        let entry = self.by_key.get_mut(key)?.get_mut(&at)?;
        if let Some(named) = self.lru.remove(&entry.used_at) {
            self.clock += 1;
            entry.used_at = self.clock;
            self.lru.insert(self.clock, named);
        }
        Some(&mut entry.data)
    }

    /// Stores a tile, evicting others if it must.
    ///
    /// # Errors
    ///
    /// An empty key, a bad coordinate or size, or [`TileError::Budget`], after which nothing has changed.
    pub fn set(&mut self, key: &str, tx: u32, ty: u32, data: Vec<u8>) -> Result<(), TileError> {
        if key.is_empty() {
            return Err(TileError::EmptyKey);
        }
        let at = position(tx, ty)?;
        if data.len() != RGBA_TILE_BYTES && data.len() != MASK_TILE_BYTES {
            return Err(TileError::Size);
        }
        let (old_len, old_use) = self
            .by_key
            .get(key)
            .and_then(|t| t.get(&at))
            .map_or((0, None), |e| (e.data.len(), Some(e.used_at)));
        let needed = self.used - old_len + data.len();
        if needed > self.budget {
            // Nothing is touched until the tile is known to fit with every other one evicted.
            if self.on_evict.is_none() || data.len() > self.budget {
                return Err(TileError::Budget {
                    needed,
                    budget: self.budget,
                });
            }
            self.evict(needed, old_use);
        }
        if let Some(stamp) = old_use {
            self.lru.remove(&stamp);
        }
        self.clock += 1;
        self.used = self.used - old_len + data.len();
        self.lru.insert(self.clock, (key.to_owned(), at));
        let entry = Entry {
            data,
            used_at: self.clock,
        };
        match self.by_key.get_mut(key) {
            Some(tiles) => {
                tiles.insert(at, entry);
            }
            None => {
                self.by_key
                    .insert(key.to_owned(), BTreeMap::from([(at, entry)]));
            }
        }
        Ok(())
    }

    /// Evicts oldest first, never the tile stamped `keep`, until `projected` bytes fit.
    fn evict(&mut self, mut projected: usize, keep: Option<u64>) {
        while projected > self.budget {
            let Some(oldest) = self.lru.keys().copied().find(|&s| Some(s) != keep) else {
                return;
            };
            let Some((key, at)) = self.lru.remove(&oldest) else {
                return;
            };
            let Some(data) = self.take(&key, at) else {
                continue;
            };
            projected -= data.len();
            if let Some(f) = &mut self.on_evict {
                f(&key, at.1, at.0, data);
            }
        }
    }

    /// Removes a tile from `by_key` and the byte count; the caller removes its LRU entry.
    fn take(&mut self, key: &str, at: At) -> Option<Vec<u8>> {
        let tiles = self.by_key.get_mut(key)?;
        let entry = tiles.remove(&at)?;
        if tiles.is_empty() {
            self.by_key.remove(key);
        }
        self.used -= entry.data.len();
        Some(entry.data)
    }

    /// Removes every tile of `key`.
    pub fn delete(&mut self, key: &str) {
        for entry in self
            .by_key
            .remove(key)
            .into_iter()
            .flat_map(BTreeMap::into_values)
        {
            self.lru.remove(&entry.used_at);
            self.used -= entry.data.len();
        }
    }

    /// Removes one tile, if it is there.
    ///
    /// # Errors
    ///
    /// [`TileError::Coordinate`].
    pub fn delete_tile(&mut self, key: &str, tx: u32, ty: u32) -> Result<(), TileError> {
        let at = position(tx, ty)?;
        if let Some(entry) = self.by_key.get(key).and_then(|t| t.get(&at)) {
            self.lru.remove(&entry.used_at);
            self.take(key, at);
        }
        Ok(())
    }

    /// Blits a straight RGBA raster into `key`'s tiles at layer offset (`dx`, `dy`); negative coordinates
    /// clip.
    ///
    /// # Errors
    ///
    /// A malformed raster, a mask tile under `key`, or [`TileError::Budget`] before anything is written
    /// when the new tiles cannot fit and nothing may be evicted.
    pub fn write_raster(
        &mut self,
        key: &str,
        raster: &RasterData,
        dx: i32,
        dy: i32,
    ) -> Result<(), TileError> {
        let (w, h) = (raster.width, raster.height);
        if raster.rgba.len() != plane_len(w, h, 4, "raster")? {
            return Err(TileError::Length("raster"));
        }
        self.write_plane(key, &raster.rgba, (w, h), 4, (dx, dy))
    }

    /// [`Self::write_raster`] for one-channel coverage.
    ///
    /// # Errors
    ///
    /// As [`Self::write_raster`].
    pub fn write_mask(
        &mut self,
        key: &str,
        mask: &MaskData,
        dx: i32,
        dy: i32,
    ) -> Result<(), TileError> {
        let (w, h) = (mask.width, mask.height);
        if mask.alpha.len() != plane_len(w, h, 1, "mask")? {
            return Err(TileError::Length("mask"));
        }
        self.write_plane(key, &mask.alpha, (w, h), 1, (dx, dy))
    }

    fn write_plane(
        &mut self,
        key: &str,
        src: &[u8],
        (width, height): (u32, u32),
        channels: usize,
        (dx, dy): (i32, i32),
    ) -> Result<(), TileError> {
        let (dx, dy) = (i64::from(dx), i64::from(dy));
        let region = [
            dx.max(0),
            dy.max(0),
            (dx + i64::from(width)).min(PIXEL_LIMIT),
            (dy + i64::from(height)).min(PIXEL_LIMIT),
        ];
        let tile_bytes = MASK_TILE_BYTES * channels;
        if self.on_evict.is_none() {
            let mut missing = 0;
            for s in spans(region, (dx, dy), width, channels) {
                missing += usize::from(!self.has(key, s.tx, s.ty)?);
            }
            let needed = self.used + missing * tile_bytes;
            if needed > self.budget {
                return Err(TileError::Budget {
                    needed,
                    budget: self.budget,
                });
            }
        }
        for s in spans(region, (dx, dy), width, channels) {
            let at = position(s.tx, s.ty)?;
            if self.touch(key, at).is_none() {
                self.set(key, s.tx, s.ty, vec![0; tile_bytes])?;
            }
            let Some(tile) = self.touch(key, at).filter(|t| t.len() == tile_bytes) else {
                return Err(TileError::Channels {
                    key: key.to_owned(),
                    tx: s.tx,
                    ty: s.ty,
                });
            };
            let tile_rows = tile[s.tile_at..].chunks_mut(TILE_ROW * channels);
            let src_rows = src[s.plane_at..].chunks(index(i64::from(width)) * channels);
            for (to, from) in tile_rows.zip(src_rows).take(s.rows) {
                to[..s.run].copy_from_slice(&from[..s.run]);
            }
        }
        Ok(())
    }

    /// Reads `rect` of a `layer_w` x `layer_h` layer (layer pixels); outside it and in missing tiles the
    /// pixels are 0,0,0,0.
    ///
    /// # Errors
    ///
    /// A rect past the limits, or a mask tile under `key`.
    pub fn read_rect(
        &mut self,
        key: &str,
        layer_w: u32,
        layer_h: u32,
        rect: PixelRect,
    ) -> Result<RasterData, TileError> {
        let len = plane_len(rect.w, rect.h, 4, "rect")?;
        let mut rgba = try_filled(len).ok_or(TileError::Memory)?;
        self.read_plane(key, (layer_w, layer_h), rect, 4, &mut rgba)?;
        Ok(RasterData {
            width: rect.w,
            height: rect.h,
            rgba,
        })
    }

    /// Reads `rect` of a `mask_w` x `mask_h` mask; outside it and in missing tiles the coverage is 0.
    ///
    /// # Errors
    ///
    /// A rect past the limits, or an RGBA tile under `key`.
    pub fn read_mask_rect(
        &mut self,
        key: &str,
        mask_w: u32,
        mask_h: u32,
        rect: PixelRect,
    ) -> Result<MaskData, TileError> {
        let len = plane_len(rect.w, rect.h, 1, "rect")?;
        let mut alpha = try_filled(len).ok_or(TileError::Memory)?;
        self.read_plane(key, (mask_w, mask_h), rect, 1, &mut alpha)?;
        Ok(MaskData {
            width: rect.w,
            height: rect.h,
            alpha,
        })
    }

    fn read_plane(
        &mut self,
        key: &str,
        (plane_w, plane_h): (u32, u32),
        rect: PixelRect,
        channels: usize,
        out: &mut [u8],
    ) -> Result<(), TileError> {
        let (x, y) = (i64::from(rect.x), i64::from(rect.y));
        let region = [
            x.max(0),
            y.max(0),
            (x + i64::from(rect.w))
                .min(i64::from(plane_w))
                .min(PIXEL_LIMIT),
            (y + i64::from(rect.h))
                .min(i64::from(plane_h))
                .min(PIXEL_LIMIT),
        ];
        let tile_bytes = MASK_TILE_BYTES * channels;
        for s in spans(region, (x, y), rect.w, channels) {
            let Some(tile) = self.touch(key, position(s.tx, s.ty)?) else {
                continue;
            };
            if tile.len() != tile_bytes {
                return Err(TileError::Channels {
                    key: key.to_owned(),
                    tx: s.tx,
                    ty: s.ty,
                });
            }
            let tile_rows = tile[s.tile_at..].chunks(TILE_ROW * channels);
            let out_rows = out[s.plane_at..].chunks_mut(index(i64::from(rect.w)) * channels);
            for (to, from) in out_rows.zip(tile_rows).take(s.rows) {
                to[..s.run].copy_from_slice(&from[..s.run]);
            }
        }
        Ok(())
    }
}
