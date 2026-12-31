// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The player of a sound or video link (`playChatMedia`, app.ts). The window's web view plays the engine's
//! `/api/chat/media`, as the `<video>` of the old app does. A window without web views offers the system's player.

use std::path::Path;

use egui::{Align, Context, EmbeddedView, Id, Label, Layout, Role, TextWrapMode, Ui, vec2};
use lucid_api::knowledge::encode_uri_component;
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::Dialog;
use lucid_ui_kit::type_scale::TITLE;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button};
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
                    Web::Page(views.open(Source::Remote { url, sandbox: "" }))
                });
        }
        if let Web::Page(view) = &self.web {
            let events = view.events();
            open = !events.contains(&Event::Closed);
            if events.iter().any(|e| matches!(e, Event::Failed(_))) {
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
                match &mut self.web {
                    Web::Page(view) => page(ui, view, self.clip.kind, &name),
                    _ => {
                        if !system(ui, &self.clip, desktop.as_ref(), ctx) {
                            open = false;
                        }
                    }
                }
            });
        open && shown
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
    let room = (ui.ctx().content_rect().height() * TALL - HEAD).max(SOUND);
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

/// The way out of a window that plays nothing itself; false once the file went to the system.
fn system(ui: &mut Ui, clip: &Clip, desktop: Option<&Desktop>, ctx: &AreaCtx<'_>) -> bool {
    let mut stays = true;
    ui.vertical_centered(|ui| {
        ui.label("This window can't play it.");
        ui.add_space(6.0);
        if button(ui, "Open in system player").clicked() {
            if exact_file(&clip.path) && desktop.is_some_and(|d| (d.open_file)(&clip.path)) {
                stays = false;
            } else {
                let mut t = ToastOpts::new(
                    "Couldn't play the file",
                    "The file may have moved or its format isn't supported.",
                )
                .timeout(5000.0);
                t.tone = ToastTone::Warn;
                ctx.toast(t);
            }
        }
    });
    stays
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
        real.strip_prefix(r"\\?\")
            .unwrap_or(real)
            .eq_ignore_ascii_case(path)
    } else {
        real == path
    };
    same && Path::new(path).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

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
