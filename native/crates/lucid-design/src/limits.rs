// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Hard caps of the Design suite (`limits.ts`). Every parser and encoder refuses input beyond them.
//! `MAX_SIDE` and `MAX_RASTER_PIXELS` mirror Chromium's canvas limits.

/// Widest or tallest document, layer or mask in pixels.
pub const MAX_SIDE: u32 = 65_535;
/// Largest area of one raster in pixels (32768 * 8192).
pub const MAX_RASTER_PIXELS: u64 = 268_435_456;
/// Layers (and masks) per document.
pub const MAX_LAYERS: usize = 512;
/// Vector shapes per document.
pub const MAX_SHAPES: usize = 20_000;
/// Path commands per document.
pub const MAX_PATH_CMDS: usize = 200_000;
/// Mask hints per document.
pub const MAX_HINTS: usize = 256;
/// Keyframes per document.
pub const MAX_KEYS: usize = 10_000;
/// Rendered frames of a timeline.
pub const MAX_FRAMES: usize = 1_000;
/// Frames of a GIF.
pub const MAX_GIF_FRAMES: usize = 600;
/// Names and labels, in UTF-16 units.
pub const MAX_LABEL: usize = 200;
/// Default memory budget of a tile store.
pub const DEFAULT_TILE_BUDGET_BYTES: usize = 1_610_612_736;
/// Agent op batches are capped per request.
pub const OPS_BATCH_MAX: usize = 200;
/// Strokes per hint: a traced hint is small structured data, never a bulk channel.
pub const MAX_STROKES_PER_HINT: usize = 256;
/// Points per stroke.
pub const MAX_POINTS_PER_STROKE: usize = 20_000;
/// Text content of a vector text shape, in UTF-16 units.
pub const MAX_TEXT: usize = 2_000;
