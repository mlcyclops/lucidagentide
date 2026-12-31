// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Images a tool produced (`renderToolImages` in app.ts): a card titled "Generated image" (or the
//! tool's title) with each picture, at most 360 px on a side, over its Download button. Download saves
//! into the user's Downloads folder.

use std::io;
use std::path::{Path, PathBuf};

use egui::{Align, Image, Layout, Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::thread::boxed;
use lucid_ui_kit::parts::{Button, ButtonKind};
use lucid_ui_kit::type_scale::{CAPTION, NOTE};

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
        None if count > 1 => format!("{count} generated images"),
        None => "Generated image".to_owned(),
    }
}

/// A Download request: which image (or text), saved under which name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Download {
    /// The image data URL.
    pub data_url: String,
    /// The file name.
    pub file_name: String,
    /// What to write instead of an image's bytes (a message saved as markdown).
    pub text: Option<String>,
}

impl Download {
    /// `markdown` saved as `file_name` (a message's Save as .md).
    #[must_use]
    pub fn markdown(file_name: &str, markdown: &str) -> Self {
        Self {
            data_url: String::new(),
            file_name: file_name.to_owned(),
            text: Some(markdown.to_owned()),
        }
    }
}

/// Draws the card; returns the Download pressed this frame.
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
                if tile(ui, im) {
                    out = Some(Download {
                        data_url: im.data_url.as_ref().to_owned(),
                        file_name: image_file_name(
                            im.mime_type,
                            i64::try_from(i).unwrap_or(0),
                            STEM,
                        ),
                        text: None,
                    });
                }
            }
        });
    });
    out
}

/// One picture over its Download button (`.tool-img-fig`); true when Download was pressed.
fn tile(ui: &mut Ui, im: &mut ChatImage) -> bool {
    /// What a tile without a picture takes.
    const NOTICE_WIDTH: f32 = 240.0;
    /// No tile is narrower than its button.
    const BUTTON_WIDTH: f32 = 120.0;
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
    let width = picture.map_or(NOTICE_WIDTH, |(_, size)| size.x.max(BUTTON_WIDTH));
    let mut pressed = false;
    ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        if let Some((id, size)) = picture {
            ui.add(
                Image::new((id, size))
                    .fit_to_exact_size(size)
                    .corner_radius(8)
                    .bg_fill(ui.visuals().extreme_bg_color)
                    .alt_text("generated image"),
            );
        } else {
            let notice = match shown {
                Shown::Broken => "generated image (cannot be shown)",
                Shown::Decoding | Shown::Ready(_) => "Loading image\u{2026}",
            };
            CAPTION.line_label(ui, notice, l.txt_3);
        }
        let save = Button::new("Download")
            .kind(ButtonKind::Default)
            .icon("download")
            .tip("Download this image to your machine");
        pressed = ui.add(save).clicked();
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
            data_url: "data:image/png;base64,aGVsbG8=".to_owned(),
            file_name: "lucid-image-1.png".into(),
            text: None,
        };
        let a = save(&dir, &d).expect("first");
        let b = save(&dir, &d).expect("second");
        assert_ne!(a, b);
        assert_eq!(std::fs::read(&b).expect("read"), b"hello");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }
}
