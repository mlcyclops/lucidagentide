// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The app's icon in the forms the systems take, all rendered from `native/packaging/icon.svg`.

use std::path::Path;

use resvg::{tiny_skia, usvg};

use super::Result;

/// The icon as a PNG of `size` pixels square.
pub(super) fn png(repo: &Path, size: u16) -> Result<Vec<u8>> {
    let file = repo.join("native/packaging/icon.svg");
    let svg = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let pixels = u32::from(size);
    let mut map = tiny_skia::Pixmap::new(pixels, pixels).ok_or("an icon of no size")?;
    let scale = f32::from(size) / tree.size().width().max(tree.size().height());
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut map.as_mut(),
    );
    map.encode_png()
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The Windows icon file, one PNG per size that Windows asks for.
pub(super) fn ico(repo: &Path) -> Result<Vec<u8>> {
    let images = [16, 24, 32, 48, 64, 128, 256]
        .into_iter()
        .map(|size| Ok((size, png(repo, size)?)))
        .collect::<Result<Vec<_>>>()?;
    ico_of(&images)
}

/// An ICO file: a header, one entry per picture, then the pictures. A side of 256 is written as 0.
fn ico_of(images: &[(u16, Vec<u8>)]) -> Result<Vec<u8>> {
    let too_large = |_| "the icon is too large".to_owned();
    let count = u16::try_from(images.len()).map_err(too_large)?;
    let mut out = [0, 1, count].map(u16::to_le_bytes).concat();
    let mut at = out.len() + 16 * images.len();
    for (size, png) in images {
        let side = u8::try_from(*size).unwrap_or(0);
        out.extend([side, side, 0, 0]);
        out.extend([1_u16, 32].map(u16::to_le_bytes).concat());
        for n in [png.len(), at] {
            out.extend(u32::try_from(n).map_err(too_large)?.to_le_bytes());
        }
        at += png.len();
    }
    for (_, png) in images {
        out.extend(png);
    }
    Ok(out)
}

/// The macOS icon file.
pub(super) fn icns(repo: &Path) -> Result<Vec<u8>> {
    icns_of(&png(repo, 1024)?)
}

/// A PNG of 1024 pixels as a macOS icon file, which is that picture behind two headers.
fn icns_of(png: &[u8]) -> Result<Vec<u8>> {
    let size = |n: usize| {
        u32::try_from(n)
            .map(u32::to_be_bytes)
            .map_err(|_| "the icon is too large".to_owned())
    };
    let picture = png.len() + 8;
    Ok([
        b"icns",
        &size(picture + 8)?[..],
        b"ic10",
        &size(picture)?,
        png,
    ]
    .concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icns_file_counts_its_headers() {
        let file = icns_of(b"PNG").expect("small");
        assert_eq!(file, b"icns\0\0\0\x13ic10\0\0\0\x0bPNG");
    }

    #[test]
    fn an_ico_file_says_where_each_picture_lies() {
        let file = ico_of(&[(16, b"ab".to_vec()), (256, b"cde".to_vec())]).expect("small");
        assert_eq!(&file[..6], [0, 0, 1, 0, 2, 0], "an icon with two pictures");
        let entry = |i: usize| &file[6 + 16 * i..22 + 16 * i];
        assert_eq!(entry(1)[..2], [0, 0], "256 is written as 0");
        for (i, want) in [(0, &b"ab"[..]), (1, b"cde")] {
            let e = entry(i);
            let number = |at: usize| u32::from_le_bytes([e[at], e[at + 1], e[at + 2], e[at + 3]]);
            let in_file = |at| usize::try_from(number(at)).expect("in the file");
            let (len, at) = (in_file(8), in_file(12));
            assert_eq!(&file[at..at + len], want);
        }
    }
}
