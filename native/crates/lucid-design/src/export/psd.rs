// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Native PSD / PSB writer, RGB, 8 bit, layered, `PackBits` (`psd.ts`).
//!
//! Written from the public Adobe Photoshop File Formats Specification: file header (`8BPS`, version 1 =
//! PSD or 2 = PSB, 4 channels RGBA), empty color mode data, **empty** image resources (so never EXIF, XMP
//! or other metadata), the layer and mask information section, and the merged image (planes R, G, B, A).
//!
//! Layers: `doc.order` is bottom to top, which is Photoshop's record order. Every id `get_raster` returns
//! pixels for becomes a pixel layer at its `(x, y)`, whatever its kind. A group with no raster of its own
//! is flattened: its children are emitted in place, inheriting its visibility and multiplying its
//! opacity; its blend mode is pass-through. Layer scale and rotation are not applied: `get_raster`
//! returns final pixels. The layer count is negative: the merged image's first alpha channel holds its
//! transparency. Flags bit 1 marks a hidden layer. Names are a Pascal string (ASCII, `?` otherwise) plus
//! a `luni` UTF-16BE block. PSB widens the section and channel lengths to 8 bytes and the row counts to 4.

use std::borrow::Borrow;
use std::collections::HashSet;

use super::imaging::assert_frame;
use super::{ExportError, dim, invalid};
use crate::jsnum::js_round;
use crate::limits::{MAX_LABEL, MAX_LAYERS, MAX_RASTER_PIXELS};
use crate::types::{BlendMode, Doc, Layer, LayerData, RasterData};
use crate::util::{ByteWriter, clean_text};

/// The widest or tallest PSD.
pub const PSD_MAX_SIDE: u32 = 30_000;
/// The widest or tallest PSB.
pub const PSB_MAX_SIDE: u32 = 300_000;
const MAX_GROUP_DEPTH: usize = 64;

/// What [`write_psd`] writes besides the layers.
#[derive(Debug, Clone, Copy)]
pub struct PsdOptions<'a> {
    /// Ask for PSB. A side over [`PSD_MAX_SIDE`] gets it anyway.
    pub psb: bool,
    /// The merged image, the size of the document.
    pub composite: &'a RasterData,
}

/// Photoshop's key for a blend mode.
fn blend_key(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::Normal => "norm",
        BlendMode::Multiply => "mul ",
        BlendMode::Screen => "scrn",
        BlendMode::Overlay => "over",
        BlendMode::Darken => "dark",
        BlendMode::Lighten => "lite",
        BlendMode::ColorDodge => "div ",
        BlendMode::ColorBurn => "idiv",
        BlendMode::HardLight => "hLit",
        BlendMode::SoftLight => "sLit",
        BlendMode::Difference => "diff",
        BlendMode::Exclusion => "smud",
        BlendMode::Hue => "hue ",
        BlendMode::Saturation => "sat ",
        BlendMode::Color => "colr",
        BlendMode::Luminosity => "lum ",
    }
}

/// Appends the `PackBits` form of `row` (Apple TN1023): repeat packets for runs of 2..=128 at a packet
/// start, literal packets of 1..=128 that stop before a run of 3.
#[expect(
    clippy::many_single_char_names,
    reason = "index, value and the three bytes of a run"
)]
fn pack_bits_into(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let v = row[i];
        let run = row[i..].iter().take(128).take_while(|&&b| b == v).count();
        if run >= 2 {
            // -(run - 1) as int8.
            out.push(u8::try_from(257 - run).expect("2..=128"));
            out.push(v);
            i += run;
            continue;
        }
        let start = i;
        while i < row.len() && i - start < 128 {
            if matches!(row[i..], [a, b, c, ..] if a == b && a == c) {
                break;
            }
            i += 1;
        }
        out.push(u8::try_from(i - start - 1).expect("1..=128 literals"));
        out.extend_from_slice(&row[start..i]);
    }
}

/// `PackBits` of one row, as PSD RLE uses it.
///
/// # Panics
/// Never: a packet covers at most 128 bytes.
pub fn pack_bits(row: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    pack_bits_into(row, &mut out);
    out
}

/// One channel, `PackBits` per row.
struct PackedPlane {
    counts: Vec<u32>,
    data: Vec<u8>,
}

/// Packs every row of one channel (0 R, 1 G, 2 B, 3 A).
fn pack_plane(r: &RasterData, channel: usize) -> PackedPlane {
    let w = dim(r.width);
    let mut row = vec![0; w];
    let mut counts = Vec::with_capacity(dim(r.height));
    let mut data = Vec::new();
    for pixels in r.rgba.chunks_exact(w * 4) {
        for (v, px) in row.iter_mut().zip(pixels.as_chunks::<4>().0) {
            *v = px[channel];
        }
        let before = data.len();
        pack_bits_into(&row, &mut data);
        counts.push(u32::try_from(data.len() - before).expect("a row is at most 300000 px"));
    }
    PackedPlane { counts, data }
}

/// The row byte-count table: 2 bytes a row in PSD, 4 in PSB.
fn write_counts(out: &mut ByteWriter, counts: &[u32], lengths: Lengths) {
    for &n in counts {
        if lengths.psb {
            out.u32be(n);
        } else {
            out.u16be(u16::try_from(n).expect("a PSD row is at most 30000 px"));
        }
    }
}

struct PsdLayer<R> {
    name: String,
    raster: R,
    top: i32,
    left: i32,
    opacity: f64,
    visible: bool,
    blend: BlendMode,
}

/// What a group passes down to its children.
#[derive(Clone, Copy)]
struct Inherited {
    visible: bool,
    opacity: f64,
}

/// The walk over the layer tree that decides the records.
struct Collector<'d, R, F> {
    doc: &'d Doc,
    get_raster: F,
    max_side: u32,
    seen: HashSet<&'d str>,
    out: Vec<PsdLayer<R>>,
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the caller checked the value against i32::MAX"
)]
fn coordinate(v: f64) -> i32 {
    v as i32
}

impl<'d, R: Borrow<RasterData>, F: FnMut(&str) -> Option<R>> Collector<'d, R, F> {
    fn visit(&mut self, id: &'d str, parent: Inherited, depth: usize) -> Result<(), ExportError> {
        if depth > MAX_GROUP_DEPTH || self.seen.contains(id) {
            return Ok(());
        }
        let Some(layer): Option<&'d Layer> = self.doc.layers.get(id) else {
            return Ok(());
        };
        self.seen.insert(id);
        let own = if layer.opacity.is_finite() {
            layer.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let inherited = Inherited {
            visible: parent.visible && layer.visible,
            opacity: parent.opacity * own,
        };
        if let Some(raster) = (self.get_raster)(id) {
            return self.push(id, layer, raster, inherited);
        }
        if let LayerData::Group { children } = &layer.data {
            for child in children {
                self.visit(child, inherited, depth + 1)?;
            }
        }
        Ok(())
    }

    fn push(
        &mut self,
        id: &str,
        layer: &Layer,
        raster: R,
        inherited: Inherited,
    ) -> Result<(), ExportError> {
        let r = raster.borrow();
        assert_frame(r, &format!("writePsd layer {id}"))?;
        let (w, h) = (r.width, r.height);
        if w > self.max_side || h > self.max_side || u64::from(w) * u64::from(h) > MAX_RASTER_PIXELS
        {
            return Err(invalid(format!(
                "writePsd: layer {id} raster {w}x{h} exceeds the format limits"
            )));
        }
        let rounded = |v: f64| if v.is_finite() { js_round(v) } else { 0.0 };
        let (left, top) = (rounded(layer.x), rounded(layer.y));
        let limit = f64::from(i32::MAX);
        if left.abs() + f64::from(w) > limit || top.abs() + f64::from(h) > limit {
            return Err(invalid(format!(
                "writePsd: layer {id} position is out of range"
            )));
        }
        self.out.push(PsdLayer {
            name: clean_text(&layer.name, MAX_LABEL),
            raster,
            top: coordinate(top),
            left: coordinate(left),
            opacity: inherited.opacity,
            visible: inherited.visible,
            blend: layer.blend,
        });
        if self.out.len() > MAX_LAYERS {
            return Err(invalid(format!("writePsd: more than {MAX_LAYERS} layers")));
        }
        Ok(())
    }
}

/// Pascal string: length byte and ASCII (`?` for anything else), at most 255, padded to a multiple of 4.
fn pascal_name(name: &str) -> Vec<u8> {
    let mut out = vec![0];
    out.extend(name.encode_utf16().take(255).map(|u| {
        u8::try_from(u)
            .ok()
            .filter(|b| (0x20..=0x7e).contains(b))
            .unwrap_or(b'?')
    }));
    out[0] = u8::try_from(out.len() - 1).expect("at most 255");
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

/// `luni` data: UTF-16 unit count and the units, big endian, padded to a multiple of 4.
fn unicode_name(name: &str) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let count = u32::try_from(units.len()).expect("a label is at most 200 units");
    let mut out = count.to_be_bytes().to_vec();
    out.extend(units.iter().flat_map(|u| u.to_be_bytes()));
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

/// PSD or PSB section lengths.
#[derive(Clone, Copy)]
struct Lengths {
    psb: bool,
}

impl Lengths {
    fn size(self) -> usize {
        if self.psb { 8 } else { 4 }
    }

    /// Reserves a length field and returns its offset.
    fn reserve(self, out: &mut ByteWriter) -> usize {
        let at = out.len();
        for _ in 0..self.size() {
            out.u8(0);
        }
        at
    }

    fn patch(self, out: &mut ByteWriter, at: usize, len: usize) -> Result<(), ExportError> {
        if self.psb {
            out.patch_u64be(at, u64::try_from(len).expect("usize fits u64"));
        } else {
            let len = u32::try_from(len)
                .map_err(|_| invalid("writePsd: section exceeds 4 GiB; use PSB"))?;
            out.patch_u32be(at, len);
        }
        Ok(())
    }
}

/// The layer records and their channel data.
fn write_layers<R: Borrow<RasterData>>(
    out: &mut ByteWriter,
    layers: &[PsdLayer<R>],
    lengths: Lengths,
) -> Result<(), ExportError> {
    let count = i16::try_from(layers.len()).expect("at most MAX_LAYERS");
    out.i16be(-count);
    let mut channel_lengths = Vec::with_capacity(layers.len() * 4);
    for layer in layers {
        let r = layer.raster.borrow();
        let side = |v: u32| i32::try_from(v).expect("at most 300000");
        out.i32be(layer.top);
        out.i32be(layer.left);
        out.i32be(layer.top + side(r.height));
        out.i32be(layer.left + side(r.width));
        out.u16be(4);
        for channel in [-1, 0, 1, 2] {
            out.i16be(channel);
            channel_lengths.push(lengths.reserve(out));
        }
        out.ascii("8BIM");
        out.ascii(blend_key(layer.blend));
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "opacity is within 0..=1"
        )]
        out.u8(js_round(layer.opacity * 255.0) as u8);
        out.u8(0); // clipping: base
        out.u8(if layer.visible { 0 } else { 0x02 }); // flags: bit 1 = hidden
        out.u8(0); // filler
        let pascal = pascal_name(&layer.name);
        let luni = unicode_name(&layer.name);
        let len_of = |b: &[u8]| u32::try_from(b.len()).expect("a name block is short");
        out.u32be(4 + 4 + len_of(&pascal) + 12 + len_of(&luni));
        out.u32be(0); // layer mask data: none
        out.u32be(0); // blending ranges: none
        out.bytes(&pascal);
        out.ascii("8BIM");
        out.ascii("luni");
        out.u32be(len_of(&luni));
        out.bytes(&luni);
    }
    let mut at = channel_lengths.into_iter();
    for layer in layers {
        // Same order as the channel info: alpha (-1), R, G, B.
        for channel in [3, 0, 1, 2] {
            let start = out.len();
            let plane = pack_plane(layer.raster.borrow(), channel);
            out.u16be(1); // RLE
            write_counts(out, &plane.counts, lengths);
            out.bytes(&plane.data);
            let len = out.len() - start;
            lengths.patch(out, at.next().expect("four lengths a layer"), len)?;
        }
    }
    Ok(())
}

/// Writes `doc` as PSD (version 1) or PSB (version 2: asked for, or a side over [`PSD_MAX_SIDE`]).
/// `get_raster` returns the final pixels of a layer, or `None` for a layer it does not rasterize.
///
/// # Errors
/// A document side of 0 or over [`PSB_MAX_SIDE`], a composite that is malformed, not the document size or
/// over `MAX_RASTER_PIXELS`, a layer raster over the format limits or out of range, more than
/// `MAX_LAYERS`, or a PSD section over 4 GiB.
///
/// # Panics
/// Never: the checks above bound every narrowing conversion.
pub fn write_psd<R: Borrow<RasterData>>(
    doc: &Doc,
    get_raster: impl FnMut(&str) -> Option<R>,
    opts: PsdOptions<'_>,
) -> Result<Vec<u8>, ExportError> {
    let (width, height) = (doc.width, doc.height);
    if width < 1 || height < 1 {
        return Err(invalid(
            "writePsd: doc width and height must be positive integers",
        ));
    }
    if width > PSB_MAX_SIDE || height > PSB_MAX_SIDE {
        return Err(invalid(format!(
            "writePsd: {width}x{height} exceeds the {PSB_MAX_SIDE} px PSB side limit"
        )));
    }
    let psb = opts.psb || width > PSD_MAX_SIDE || height > PSD_MAX_SIDE;
    let composite = opts.composite;
    assert_frame(composite, "writePsd composite")?;
    if composite.width != width || composite.height != height {
        return Err(invalid(format!(
            "writePsd: composite is {}x{}, doc is {width}x{height}",
            composite.width, composite.height
        )));
    }
    if u64::from(width) * u64::from(height) > MAX_RASTER_PIXELS {
        return Err(invalid(format!(
            "writePsd: composite exceeds the {MAX_RASTER_PIXELS} pixel limit"
        )));
    }
    let mut collector = Collector {
        doc,
        get_raster,
        max_side: if psb { PSB_MAX_SIDE } else { PSD_MAX_SIDE },
        seen: HashSet::new(),
        out: Vec::new(),
    };
    let top = Inherited {
        visible: true,
        opacity: 1.0,
    };
    for id in &doc.order {
        collector.visit(id, top, 0)?;
    }
    let layers = collector.out;

    let lengths = Lengths { psb };
    let mut out = ByteWriter::with_capacity(1 << 16);
    // File header.
    out.ascii("8BPS");
    out.u16be(if psb { 2 } else { 1 });
    out.bytes(&[0; 6]);
    out.u16be(4); // channels: R, G, B, A
    out.u32be(height);
    out.u32be(width);
    out.u16be(8); // depth
    out.u16be(3); // color mode RGB
    out.u32be(0); // color mode data: none
    out.u32be(0); // image resources: none (never EXIF, XMP or any metadata)

    // Layer and mask information.
    let section = lengths.reserve(&mut out);
    let info = lengths.reserve(&mut out);
    if !layers.is_empty() {
        write_layers(&mut out, &layers, lengths)?;
        while !(out.len() - info - lengths.size()).is_multiple_of(4) {
            out.u8(0);
        }
    }
    let len = out.len() - info - lengths.size();
    lengths.patch(&mut out, info, len)?;
    out.u32be(0); // global layer mask info: none
    let len = out.len() - section - lengths.size();
    lengths.patch(&mut out, section, len)?;

    // Merged image: one compression field, every row count of every channel, then the channel data.
    let planes = [0, 1, 2, 3].map(|c| pack_plane(composite, c));
    out.u16be(1);
    for p in &planes {
        write_counts(&mut out, &p.counts, lengths);
    }
    for p in &planes {
        out.bytes(&p.data);
    }
    Ok(out.finish())
}
