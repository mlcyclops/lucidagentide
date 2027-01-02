// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Images a tool produced (`renderToolImages` in app.ts): a card titled "Image from a tool" (or the
//! tool's title; a tool may only have read the picture) with each picture, at most 360 px on a side, over its Download and "Send to
//! preview" buttons. Download saves into the user's Downloads folder. "Send to preview", or a press
//! on the picture, shows it in the Preview panel.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Align, CursorIcon, Image, Layout, Sense, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::{CAPTION, NOTE};
use lucid_ui_kit::widgets::tooltip;

use super::super::events::ToolImage;
use super::super::images::pictures::{Picture, SHOWN_SIDE, Shown};
use super::super::images::{
    ChatImage, MAX_TOOL_IMAGE_BYTES, MAX_TOOL_IMAGES, base64_bytes, image_file_name,
    parse_image_data_url,
};
use super::common::glyph;

/// The download file stem (`imageFileName` default).
const STEM: &str = "lucid-image";

/// The images of a `tool-image` event that are valid image data URLs within the caps.
#[must_use]
pub fn accept(images: &[ToolImage]) -> Vec<ChatImage> {
    images
        .iter()
        .filter_map(|im| {
            let p = parse_image_data_url(&im.data_url)?;
            let bytes = base64_bytes(p.base64);
            (bytes > 0 && bytes <= MAX_TOOL_IMAGE_BYTES).then(|| ChatImage {
                data_url: im.data_url.as_str().into(),
                mime_type: p.mime_type,
                bytes,
                picture: Picture::default(),
            })
        })
        .take(MAX_TOOL_IMAGES)
        .collect()
}

/// The card title (`renderToolImages`).
#[must_use]
pub fn card_title(title: Option<&str>, count: usize) -> String {
    match title.filter(|t| !t.is_empty()) {
        Some(t) => t.to_owned(),
        None if count > 1 => format!("{count} images from a tool"),
        None => "Image from a tool".to_owned(),
    }
}

/// Where a press on a picture card sends the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Dest {
    /// Saved into the Downloads folder.
    Downloads,
    /// Shown in the Preview panel, to mark up.
    Preview,
}

/// A press on a picture card (or a reply's Save): which image (or text), where it goes and under
/// which name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Download {
    /// The image data URL.
    pub data_url: Arc<str>,
    /// The file name.
    pub file_name: String,
    /// What to write instead of an image's bytes (a message saved as markdown).
    pub text: Option<String>,
    /// Saved, or shown.
    pub dest: Dest,
}

impl Download {
    /// `markdown` saved as `file_name` (a message's Save as .md).
    #[must_use]
    pub fn markdown(file_name: &str, markdown: &str) -> Self {
        Self {
            data_url: "".into(),
            file_name: file_name.to_owned(),
            text: Some(markdown.to_owned()),
            dest: Dest::Downloads,
        }
    }
}

/// Draws the card; returns what was pressed this frame.
pub fn images_ui(ui: &mut Ui, title: &str, images: &mut [ChatImage]) -> Option<Download> {
    let mut out = None;
    let l = look(ui.ctx());
    boxed(ui, &l.event, None, |ui| {
        ui.horizontal(|ui| {
            glyph(ui, "eye", 14.0, l.txt_3);
            ui.add_space(l.event.gap);
            NOTE.line_label(ui, title, l.txt_2);
        });
        ui.add_space(8.0);
        // Wrapping like `horizontal_wrapped`, but pictures of different heights line up at their tops.
        let row = vec2(ui.available_width(), 0.0);
        let layout = Layout::left_to_right(Align::Min).with_main_wrap(true);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
            for (i, im) in images.iter_mut().enumerate() {
                if let Some(dest) = tile(ui, im) {
                    out = Some(Download {
                        data_url: Arc::clone(&im.data_url),
                        file_name: image_file_name(
                            im.mime_type,
                            i64::try_from(i).unwrap_or(0),
                            STEM,
                        ),
                        text: None,
                        dest,
                    });
                }
            }
        });
    });
    out
}

/// One picture over its buttons (`.tool-img-fig`); where it was asked to go, if anywhere.
fn tile(ui: &mut Ui, im: &mut ChatImage) -> Option<Dest> {
    /// What a tile takes at least: its two buttons side by side, or the notice.
    const BAR_WIDTH: f32 = 240.0;
    let l = look(ui.ctx());
    let shown = im.picture.show(ui.ctx(), &im.data_url);
    let picture = match shown {
        Shown::Ready(texture) => {
            let size = texture.resolution_vec2();
            let longest = f32::from(SHOWN_SIDE) / size.max_elem();
            let widest = ui.max_rect().width() / size.x;
            Some((texture.id(), size * longest.min(widest).min(1.0)))
        }
        Shown::Decoding | Shown::Broken => None,
    };
    // The width is said up front, so that the row knows when to wrap.
    let width = picture.map_or(BAR_WIDTH, |(_, size)| size.x.max(BAR_WIDTH));
    let width = width.min(ui.max_rect().width());
    let mut pressed = None;
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        if let Some((id, size)) = picture {
            // Pointer only, as the old app's picture: keys reach "Send to preview".
            let image = ui.add(
                Image::new((id, size))
                    .fit_to_exact_size(size)
                    .corner_radius(8)
                    .bg_fill(ui.visuals().extreme_bg_color)
                    .alt_text("image from a tool")
                    .sense(Sense::CLICK),
            );
            let image = tooltip(
                image.on_hover_cursor(CursorIcon::ZoomIn),
                "Open in the preview panel for markup",
            );
            if image.clicked() {
                pressed = Some(Dest::Preview);
            }
        } else {
            let notice = match shown {
                Shown::Broken => "image from a tool (cannot be shown)",
                Shown::Decoding | Shown::Ready(_) => "Loading image\u{2026}",
            };
            CAPTION.line_label(ui, notice, l.txt_3);
        }
        ui.horizontal_wrapped(|ui| {
            let save = Button::new("Download")
                .kind(ButtonKind::Default)
                .icon("download")
                .tip("Download this image to your machine");
            if ui.add(save).clicked() {
                pressed = Some(Dest::Downloads);
            }
            let show = Button::new("Send to preview")
                .kind(ButtonKind::Ok)
                .icon("markup")
                .tip("Open in the Preview panel to mark up + iterate");
            if ui.add(show).clicked() {
                pressed = Some(Dest::Preview);
            }
        });
    });
    pressed
}

/// The user's Downloads folder: `$HOME/Downloads` (Windows `%USERPROFILE%`), when it exists.
#[must_use]
pub fn downloads_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let d = Path::new(&home).join("Downloads");
    d.is_dir().then_some(d)
}

/// Decodes the image and writes it into `dir`, never over an existing file (`name (2).png`, ...).
///
/// # Errors
/// `InvalidData` for a data URL that is not a valid image; any write error.
pub fn save(dir: &Path, d: &Download) -> io::Result<PathBuf> {
    let bytes = match &d.text {
        Some(text) => text.clone().into_bytes(),
        None => parse_image_data_url(&d.data_url)
            .and_then(|p| decode_base64(p.base64))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a valid image"))?,
    };
    save_new(dir, &d.file_name, &bytes)
}

/// Writes `bytes` as `file_name` in `dir`, never over an existing file.
pub(crate) fn save_new(dir: &Path, file_name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let (stem, ext) = file_name.rsplit_once('.').unwrap_or((file_name, "png"));
    for n in 1..1000 {
        let name = if n == 1 {
            file_name.to_owned()
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                io::Write::write_all(&mut f, bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many copies",
    ))
}

/// Standard base64 (padding optional); `None` on a byte outside the alphabet.
pub(in super::super) fn decode_base64(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    };
    let s = s.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut acc = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        let [_, a, b, c] = acc.to_be_bytes();
        out.extend_from_slice(&[a, b, c][..chunk.len().saturating_sub(1)]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        assert_eq!(decode_base64("aGVsbG8="), Some(b"hello".to_vec()));
        assert_eq!(decode_base64("aGk"), Some(b"hi".to_vec()));
        assert_eq!(decode_base64("a$"), None);
    }

    #[test]
    fn save_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("lucid-img-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let d = Download {
            data_url: "data:image/png;base64,aGVsbG8=".into(),
            file_name: "lucid-image-1.png".into(),
            text: None,
            dest: Dest::Downloads,
        };
        let a = save(&dir, &d).expect("first");
        let b = save(&dir, &d).expect("second");
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&b).expect("read"), b"hello");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
