// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The player of a sound or video link (`playChatMedia`, app.ts). A page of our own in the window's web view
//! plays the engine's `/api/chat/media` in a `<video>` or `<audio>`, as the old app does. Under it, and alone in a
//! window without web views, is the way to the system's player.

use std::borrow::Cow;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use egui::{Align, Context, EmbeddedView, Id, Label, Layout, Role, TextWrapMode, Ui, vec2};
use lucid_api::knowledge::encode_uri_component;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::Dialog;
use lucid_ui_kit::type_scale::TITLE;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button};
use lucid_webview::policy::{MEDIA_PAGE, MEDIA_SCRIPT};
use lucid_webview::views::{Event, Layout as PageLayout, Source, View};

use crate::areas::AreaCtx;
use crate::areas::preview::{Desktop, place_of};

/// The widest the dialog gets (`.modal.chat-media`).
const WIDTH: f32 = 960.0;
/// The share of the window's height the dialog's content gets (`max-height: 72vh`).
const TALL: f32 = 0.72;
/// Room for the sound controls.
const SOUND: f32 = 64.0;
/// The title row.
const HEAD: f32 = 40.0;
/// The row under the page.
const FOOT: f32 = 40.0;

/// What a file plays as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Video,
    Sound,
}

/// Where the engine found the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Workspace,
    /// Played only after the user's "Play once".
    Outside,
}

/// A file the engine said can play.
#[derive(Debug)]
pub(super) struct Clip {
    /// The link as pressed: `/api/chat/media` checks it again.
    pub(super) href: String,
    /// The engine's own path for it.
    pub(super) path: String,
    pub(super) kind: Kind,
    pub(super) place: Place,
}

impl Clip {
    /// `chatMediaUrl`, bridge.ts, without the token.
    fn address(&self) -> String {
        let outside = match self.place {
            Place::Outside => "&outside=yes",
            Place::Workspace => "",
        };
        format!(
            "/api/chat/media?href={}&path={}{outside}",
            encode_uri_component(&self.href),
            encode_uri_component(&self.path)
        )
    }
}

/// The open dialog. Dropping it stops the sound: the web view closes with it.
#[derive(Debug)]
pub(super) struct Player {
    clip: Clip,
    web: Web,
    /// What had the keyboard before, to give it back.
    pub(super) opener: Option<Id>,
    /// Close takes the keyboard on the first frame.
    focused: bool,
    /// For a file outside the workspace, whether it is on disk: the engine looks only when the page asks for it.
    found: Option<Arc<OnceLock<bool>>>,
    /// A press of "Open in system player" being carried out.
    handed: Option<Arc<OnceLock<bool>>>,
}

#[derive(Debug)]
enum Web {
    Untried,
    Page(View),
    /// This window has no web view, or it did not start.
    None,
}

impl Player {
    pub(super) fn new(clip: Clip, opener: Option<Id>) -> Self {
        Self {
            clip,
            web: Web::Untried,
            opener,
            focused: false,
            found: None,
            handed: None,
        }
    }

    /// Draws the dialog; false once it closed.
    pub(super) fn show(&mut self, egui: &Context, ctx: &AreaCtx<'_>) -> bool {
        let desktop = Desktop::of(egui);
        let views = desktop.as_ref().and_then(|d| d.views.as_ref());
        let mut open = true;
        if matches!(self.web, Web::Untried) {
            self.web = views
                .zip(ctx.engine().src_url(&self.clip.address()))
                .map_or(Web::None, |(views, url)| {
                    Web::Page(views.open(element(self.clip.kind, &url)))
                });
            if self.clip.place == Place::Outside {
                let path = self.clip.path.clone();
                self.found = Some(off_ui(egui, move || Path::new(&path).is_file()));
            }
        }
        // The old app's `<video>` reports a moved file as an `error`, which a frame cannot.
        if self.found.as_ref().and_then(|f| f.get()) == Some(&false) {
            not_played(ctx);
            return false;
        }
        match self.handed.as_ref().and_then(|h| h.get()) {
            Some(true) => return false,
            Some(false) => {
                self.handed = None;
                not_played(ctx);
            }
            None => {}
        }
        if let Web::Page(view) = &self.web {
            let mut failed = false;
            for event in view.events() {
                match event {
                    Event::Closed => open = false,
                    Event::Failed(_) => failed = true,
                    // Escape pressed in the media or in the page around it, which has the keyboard then.
                    Event::Message(m) if m.kind == "host-escape" || m.kind == "media-escape" => {
                        view.blur();
                        open = false;
                    }
                    _ => {}
                }
            }
            if failed {
                self.web = Web::None;
            }
        }
        if let (Web::Page(_), Some(views)) = (&self.web, views) {
            views.keep();
        }
        // `split(/[\\/]/).pop()`.
        let file = self.clip.path.rsplit(['/', '\\']).next();
        let name = file.unwrap_or_default().to_owned();
        let mut shown = open;
        Dialog::new(Id::unique("chat-media"), &name)
            .width(WIDTH)
            .show(egui, &mut shown, |ui| {
                if self.head(ui, &name) {
                    open = false;
                }
                ui.add_space(12.0);
                if let Web::Page(view) = &mut self.web {
                    page(ui, view, self.clip.kind, &name);
                }
                self.system(ui, desktop.as_ref());
            });
        open && shown
    }

    /// The system's own player, under the page too: a page cannot say that it failed to decode the file.
    fn system(&mut self, ui: &mut Ui, desktop: Option<&Desktop>) {
        ui.vertical_centered(|ui| {
            if matches!(self.web, Web::Page(_)) {
                ui.add_space(8.0);
            } else {
                ui.label("This window can't play it.");
                ui.add_space(6.0);
            }
            if button(ui, "Open in system player").clicked() && self.handed.is_none() {
                let path = self.clip.path.clone();
                let open = desktop.map(|d| Arc::clone(&d.open_file));
                self.handed = Some(off_ui(ui.ctx(), move || {
                    exact_file(&path) && open.is_some_and(|open| open(&path))
                }));
            }
        });
    }

    /// The name and Close; true when Close was pressed.
    fn head(&mut self, ui: &mut Ui, name: &str) -> bool {
        let ink = look(ui.ctx()).txt;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), HEAD),
            Layout::right_to_left(Align::Center),
            |ui| {
                let close = button(ui, "Close");
                if !self.focused {
                    self.focused = true;
                    close.request_focus();
                }
                ui.add_space(12.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let text = TITLE.one_line(ui.ctx(), name, ink, ui.available_width());
                    ui.add(Label::new(text).wrap_mode(TextWrapMode::Extend))
                        .on_hover_text(&self.clip.path);
                });
                close.clicked()
            },
        )
        .inner
    }
}

/// Reserves the web view's place.
fn page(ui: &mut Ui, view: &mut View, kind: Kind, name: &str) {
    let width = ui.available_width();
    let room = (ui.ctx().content_rect().height() * TALL - HEAD - FOOT).max(SOUND);
    let (height, role) = match kind {
        Kind::Video => ((width * 9.0 / 16.0).min(room), Role::Video),
        Kind::Sound => (SOUND, Role::Audio),
    };
    let [r, g, b, _] = look(ui.ctx()).bg_1.to_array();
    view.lay_out(PageLayout {
        width: width.round().into(),
        height: height.round().into(),
        zoom: 1.0,
        device: false,
        ground: [r, g, b],
    });
    let place = ui.add(
        EmbeddedView::new(place_of(view.id()))
            .above()
            .size(vec2(width, height)),
    );
    ui.ctx().accesskit_node_builder(place.id, |n| {
        n.set_role(role);
        n.set_label(name);
    });
}

/// The page that plays `url`, with the `<video>` attributes of the old app. A frame on the address alone is no
/// way to do it: `WebKit` shows such a frame as a small still picture that never plays.
fn element(kind: Kind, url: &str) -> Source {
    let tag = match kind {
        Kind::Video => "video",
        Kind::Sound => "audio",
    };
    let src = url.replace('&', "&amp;").replace('"', "&quot;");
    // The view's own policy allows this machine; the page narrows that to the engine's origin.
    let origin = url::Url::parse(url).map_or_else(
        |_| "'none'".to_owned(),
        |u| u.origin().ascii_serialization(),
    );
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"media-src {origin}\">\
         <style>html,body{{margin:0;height:100%}}\
         video,audio{{display:block;width:100%}}video{{height:100%}}</style>\
         <{tag} controls autoplay playsinline controlslist=\"nodownload noremoteplayback\" src=\"{src}\"></{tag}>\
         <script>{MEDIA_SCRIPT}</script>"
    );
    Source::Document {
        mime: MEDIA_PAGE,
        body: body.into_bytes(),
        sandbox: Some("allow-scripts"),
    }
}

fn not_played(ctx: &AreaCtx<'_>) {
    let mut t = ToastOpts::new(
        "Couldn't play the file",
        "The file may have moved or its format isn't supported.",
    )
    .timeout(5000.0);
    t.tone = ToastTone::Warn;
    ctx.toast(t);
}

/// Asks the file system, or the system's opener, on a thread of its own: a slow or dead mount must not stop the
/// window. The answer brings a frame.
fn off_ui(egui: &Context, ask: impl FnOnce() -> bool + Send + 'static) -> Arc<OnceLock<bool>> {
    let answer = Arc::new(OnceLock::new());
    let (reply, egui) = (Arc::clone(&answer), egui.clone());
    std::thread::spawn(move || {
        // Set once, by this thread alone.
        let _ = reply.set(ask());
        egui.request_repaint();
    });
    answer
}

/// `canonicalize`'s Windows form as the engine writes a path: `\\?\C:\a` is `C:\a`, and
/// `\\?\UNC\host\share` is `\\host\share`.
fn plain(real: &str) -> Cow<'_, str> {
    match real.strip_prefix(r"\\?\UNC\") {
        Some(share) => Cow::Owned(format!(r"\\{share}")),
        None => Cow::Borrowed(real.strip_prefix(r"\\?\").unwrap_or(real)),
    }
}

/// `chatMediaResponse`'s rule, which the system's player would pass by: the file is exactly the path the engine
/// answered and the user read, not one a link or a junction leads on to.
fn exact_file(path: &str) -> bool {
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    let Some(real) = real.to_str() else {
        return false;
    };
    let same = if cfg!(windows) {
        plain(real).eq_ignore_ascii_case(path)
    } else {
        real == path
    };
    same && Path::new(path).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_long_form_of_a_windows_path_reads_as_the_engine_writes_it() {
        for (real, engine) in [
            (r"\\?\C:\work\a.mp4", r"C:\work\a.mp4"),
            (r"\\?\UNC\host\share\a.mp4", r"\\host\share\a.mp4"),
            (r"\\host\share\a.mp4", r"\\host\share\a.mp4"),
            (r"C:\UNC\a.mp4", r"C:\UNC\a.mp4"),
            ("/work/a.mp4", "/work/a.mp4"),
            ("", ""),
        ] {
            assert_eq!(plain(real), engine, "{real}");
        }
    }

    #[test]
    fn a_link_in_the_path_is_not_the_file_that_was_shown() {
        let tmp = std::env::temp_dir().join(format!("lucid-exact-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("real")).expect("folder");
        let base = std::fs::canonicalize(&tmp).expect("real folder");
        let base = base.to_str().expect("utf-8").trim_start_matches(r"\\?\");
        let file = format!("{base}{0}real{0}a.mp4", std::path::MAIN_SEPARATOR);
        std::fs::write(&file, b"x").expect("file");
        assert!(exact_file(&file), "{file}");
        assert!(
            !exact_file(&format!("{base}{}real", std::path::MAIN_SEPARATOR)),
            "a folder"
        );
        assert!(!exact_file(&format!("{file}.gone")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(tmp.join("real"), tmp.join("link")).expect("link");
            assert!(!exact_file(&format!("{base}/link/a.mp4")));
        }
        std::fs::remove_dir_all(&tmp).expect("cleanup");
    }
}
