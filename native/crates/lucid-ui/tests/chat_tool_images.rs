// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! CHAT-038, CHAT-039, APPC-119: the pictures a tool produced are drawn in the thread, bounded, with a
//! notice where one cannot be shown, and Download saves the file. Driven with real input.

mod chat_fake;

use std::io::Cursor;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine as _;
use egui::accesskit::Role;
use egui::{Key, Rect, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use lucid_ui::areas::chat::ChatArea;
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, EngineStream, Requests, StreamCall,
};
use lucid_ui::shell::{MIN_SIZE, Shell};
use lucid_ui_kit::audit::audit_harness;

const NARROW: Vec2 = Vec2::new(MIN_SIZE[0], MIN_SIZE[1]);
const PICTURE: &str = "generated image";
const NOTICE: &str = "generated image (cannot be shown)";

/// Answers `/api/chat` with one turn and nothing else.
#[derive(Debug, Clone)]
struct OneTurn(String);

impl OneTurn {
    /// A turn whose tool produced these images.
    fn with(urls: &[&str]) -> Self {
        let images: Vec<_> = urls
            .iter()
            .map(|u| serde_json::json!({ "dataUrl": u, "mimeType": "image/png" }))
            .collect();
        let image = serde_json::json!({ "type": "tool-image", "images": images });
        let done = serde_json::json!({ "type": "done", "text": "ok" });
        Self(format!("{image}\n{done}\n"))
    }
}

impl Engine for OneTurn {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        if call.path == "/api/chat" {
            reply(Ok(self.0.clone()));
        } else {
            reply(Err(EngineError::NotStarted));
        }
    }

    fn is_running(&self) -> bool {
        true
    }

    fn stream(&self, call: StreamCall) -> EngineStream {
        chat_fake::stream_over(self, call)
    }
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_fn(width, height, |x, y| {
        let channel = |v: u32| u8::try_from(v % 256).unwrap_or_default();
        image::Rgba([channel(x), channel(y), 160, 255])
    });
    let mut out = Cursor::new(Vec::new());
    picture
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("encodes");
    out.into_inner()
}

fn url(bytes: &[u8]) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:image/png;base64,{data}")
}

struct Direct {
    area: ChatArea,
    requests: Requests,
    engine: OneTurn,
}

/// The chat area alone, after a turn that produced `urls`.
fn direct(urls: &[&str]) -> Harness<'static, Direct> {
    let state = Direct {
        area: ChatArea::default(),
        requests: Requests::default(),
        engine: OneTurn::with(urls),
    };
    let mut h = Harness::builder().with_size(NARROW).build_ui_state(
        |ui, s: &mut Direct| {
            let ctx = AreaCtx::new(lucid_ui_kit::theme::lucid_dark(), &s.requests, &s.engine);
            s.area.composer_ui(ui, &ctx);
            s.area.ui(ui, &ctx);
        },
        state,
    );
    send(&mut h);
    h
}

/// The whole window at `size`, after the same turn.
fn shell(urls: &[&str], theme: &str, size: Vec2) -> Harness<'static, Shell> {
    let mut shell = Shell::new(Box::new(OneTurn::with(urls)));
    shell.set_theme(theme);
    let mut h = Harness::builder()
        .with_size(size)
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    send(&mut h);
    h
}

fn send<S>(h: &mut Harness<'static, S>) {
    h.run_steps(3);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.get_by_role(Role::MultilineTextInput).type_text("draw");
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
}

/// Steps until `count` widgets say `label`: pictures are decoded on another thread.
fn until<S>(h: &mut Harness<'static, S>, label: &str, count: usize) {
    let end = Instant::now() + Duration::from_secs(60);
    while h.query_all_by_label(label).count() != count {
        assert!(Instant::now() < end, "{count} of '{label}' never came");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    h.run_steps(3);
}

fn rects<S>(h: &Harness<'static, S>, label: &str) -> Vec<Rect> {
    h.query_all_by_label(label).map(|n| n.rect()).collect()
}

fn downloads(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("lucid-tool-img-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    dir
}

#[test]
fn a_picture_is_drawn_bounded_and_downloads_by_pointer_and_keys() {
    let bytes = png(1440, 720);
    let mut h = direct(&[&url(&bytes)]);
    let dir = downloads("save");
    h.state_mut().area.set_downloads_dir(dir.clone());
    until(&mut h, PICTURE, 1);
    assert_eq!(
        h.get_by_label(PICTURE).rect().size(),
        Vec2::new(360.0, 180.0)
    );
    assert!(h.query_by_label(NOTICE).is_none());

    h.get_by_label("Download").click();
    h.run_steps(3);
    let toasts = h.state().requests.take_toasts();
    assert_eq!(toasts[0].title, "Image saved");
    let saved = std::fs::read(dir.join("lucid-image-1.png")).expect("saved");
    assert_eq!(
        saved, bytes,
        "the file as the tool made it, not the shrunk copy"
    );

    h.get_by_label("Download").focus();
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(dir.join("lucid-image-1 (2).png").is_file());
    std::fs::remove_dir_all(&dir).expect("cleanup");
}

#[test]
fn what_cannot_be_shown_says_so_and_still_downloads() {
    // Base64 of bytes that are no picture, and a PNG header that claims 40000 x 40000.
    let mut huge = Vec::new();
    let mut encoder = png::Encoder::new(&mut huge, 40_000, 40_000);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().expect("header");
    writer.write_chunk(png::chunk::IDAT, &[]).expect("chunk");
    drop(writer);
    let mut h = direct(&["data:image/png;base64,QUJDREVG", &url(&huge)]);
    until(&mut h, NOTICE, 2);
    assert!(h.query_by_label(PICTURE).is_none());
    assert_eq!(h.get_all_by_label("Download").count(), 2);
}

#[test]
fn several_pictures_wrap_inside_a_narrow_window() {
    let (wide, tall, tiny) = (url(&png(800, 400)), url(&png(200, 600)), url(&png(8, 8)));
    let mut h = direct(&[&wide, &tall, &wide, &tiny, &wide]);
    until(&mut h, PICTURE, 5);
    let pictures = rects(&h, PICTURE);
    let buttons = rects(&h, "Download");
    assert_eq!(pictures[1].size(), Vec2::new(120.0, 360.0), "a tall one");
    assert_eq!(pictures[3].size(), Vec2::new(8.0, 8.0), "not enlarged");
    let tiles: Vec<Rect> = pictures
        .iter()
        .zip(&buttons)
        .map(|(p, b)| p.union(*b))
        .collect();
    for (i, a) in tiles.iter().enumerate() {
        assert!(a.left() >= 0.0 && a.right() <= NARROW.x, "{i}: {a:?}");
        for b in &tiles[i + 1..] {
            assert!(!a.shrink(1.0).intersects(*b), "{a:?} over {b:?}");
        }
    }
}

#[test]
fn the_card_is_clean_and_reachable_in_every_window() {
    let good = url(&png(640, 360));
    let urls = [good.as_str(), "data:image/png;base64,QUJDREVG"];
    for theme in ["lucid-dark", "lucid-light"] {
        for size in [
            NARROW,
            Vec2::new(1320.0, 860.0),
            Vec2::new(1920.0, 1080.0),
            Vec2::new(2560.0, 1440.0),
        ] {
            let mut h = shell(&urls, theme, size);
            until(&mut h, PICTURE, 1);
            until(&mut h, NOTICE, 1);
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{theme} {size}: {report:?}");
            let picture = h.get_by_label(PICTURE).rect();
            assert!(picture.right() <= size.x, "{theme} {size}: {picture:?}");
            // The pointer reaches the button: nothing lies over it. (A press would write into the
            // user's own Downloads folder.)
            let last = h.get_all_by_label("Download").last().expect("a button");
            last.hover();
            h.run_steps(8);
            assert!(
                h.query_by_label("Download this image to your machine")
                    .is_some(),
                "{theme} {size}"
            );
        }
    }
}
