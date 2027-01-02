// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `remote` area: sharing this session and joining another one. Both live in floating docks
//! (`app.ts` `openSharePanel`, `openJoinPanel`) that stay while other places open; guests with an
//! edit link reach this machine through `inbox.rs`. See PORTING.md.

mod dock;
mod host;
mod inbox;
mod join;
mod join_view;
mod links;
pub(crate) mod phone;
mod share;
mod view;

use std::time::Duration;

use egui::{Context, Event, Id, Key, Modifiers, Rect, Ui};
use lucid_ui_kit::parts::Button;

use self::dock::{Dock, Pill, Press, Spec};
use self::host::Host;
use self::inbox::Inbox;
use self::join::Join;
use self::join_view::JoinDock;
use self::phone::Phone;
use self::share::{Busy, Share};
use self::view::ShareDock;
use super::chat::parts::guest::{GuestsGone, GuestsHold};
use super::{Area, AreaCtx, AreaId, ShellEvent};

/// Show Session Share, also from behind its pill (`#railShare`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenShare;

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(RemoteArea::default())
}

fn live_id() -> Id {
    Id::unique("lucid-share-live")
}

/// Whether a share is live, for the dot on the rail.
pub(crate) fn is_live(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(live_id())).unwrap_or(false)
}

static SHARE: Spec = Spec {
    key: "lucid.shareDock.v1",
    layer: "lucid-share-dock",
    name: "Session Share",
    icon: "shareLive",
    left: false,
    minimize: "Minimize Session Share|Keeps sharing; a pill in the status bar brings it back",
    close: "Close Session Share",
};

static JOIN: Spec = Spec {
    key: "lucid.joinDock.v1",
    layer: "lucid-join-dock",
    name: "Watch a shared session",
    icon: "eye",
    left: true,
    minimize: "Minimize the watched session|Keeps watching",
    close: "Close and leave|Leaves the session",
};

/// The dock the user last pressed or opened: Esc is for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Front {
    Share,
    Join,
}

/// Collaboration with other machines and people.
#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent flags")]
pub struct RemoteArea {
    share: Share,
    host: Host,
    inbox: Inbox,
    join: Join,
    phone: Phone,
    share_dock: Dock,
    join_dock: Dock,
    front: Option<Front>,
    /// The participants list is open.
    people: bool,
    /// The invite field takes the keyboard on its next draw.
    focus_link: bool,
    /// Guests could drive at the last look.
    drove: bool,
    /// Waiting guest prompts were told to hold while the share stops.
    holding: bool,
}

impl Default for RemoteArea {
    fn default() -> Self {
        Self {
            share: Share::default(),
            host: Host::default(),
            inbox: Inbox::default(),
            join: Join::default(),
            phone: Phone::default(),
            share_dock: Dock::new(&SHARE),
            join_dock: Dock::new(&JOIN),
            front: None,
            people: false,
            focus_link: false,
            drove: false,
            holding: false,
        }
    }
}

impl RemoteArea {
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(hosting_started) = self.host.land(ctx) {
            self.share.refresh();
            if hosting_started {
                self.share.close_form();
            }
        }
        self.share.land(ctx);
        if !ctx.engine().is_running() {
            self.share.forget();
            self.host.forget();
        }
        let live = self.share.drives().then(|| self.share.generation());
        self.inbox.land(ctx, live);
        // While a stop is under way nothing is known to have ended yet, but no guest prompt runs.
        if self.share.busy == Some(Busy::Stopping) {
            if !self.holding {
                self.holding = true;
                ctx.raise(ShellEvent::of(GuestsHold(true)));
            }
        } else if self.share.busy.is_none() {
            let drives = self.share.drives();
            if self.drove && !drives {
                ctx.raise(ShellEvent::of(GuestsGone));
                self.holding = false;
            } else if self.holding && !self.share.stop_unsure {
                // The engine said the share is still live: what waits may run again.
                ctx.raise(ShellEvent::of(GuestsHold(false)));
                self.holding = false;
            }
            self.drove = drives;
        }
    }

    /// Asks the engine what is due. Returns when to look again.
    fn poll(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> Option<f64> {
        let shown = self.share_dock.is_shown();
        // Another window, or a browser, may have changed the share meanwhile.
        let focused = ui.input(|i| {
            let mut events = i.events.iter();
            events.any(|e| matches!(e, Event::WindowFocused(true)))
        });
        if focused && shown && !self.share.live() && self.share.busy.is_none() {
            self.share.refresh();
            self.host.refresh();
        }
        let share = self.share.poll(ctx, self.share_dock.is_open());
        if self.share.take_inbox_due() {
            self.inbox.read(ctx, self.share.generation());
        }
        let host = if shown && !self.share.live() {
            self.host.poll(ctx)
        } else {
            None
        };
        [share, host].into_iter().flatten().reduce(f64::min)
    }

    fn open_share(&mut self, ctx: &AreaCtx<'_>) {
        self.share_dock.open(ctx.prefs());
        self.front = Some(Front::Share);
        self.share.show_cached(ctx);
        self.share.refresh_unless_asked();
        self.host.refresh();
    }

    fn open_join(&mut self, ctx: &AreaCtx<'_>) {
        self.join_dock.open(ctx.prefs());
        self.front = Some(Front::Join);
        self.focus_link = !self.join.is_live();
    }

    fn close_share(&mut self) {
        self.share_dock.close();
        self.people = false;
    }

    /// Who has the keys: the dock that was pressed or opened last. Esc closes Session Share (the
    /// share goes on) and puts a watched session behind its pill.
    fn keys(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let pressed = ui.input(|i| {
            let any = i.pointer.any_pressed();
            any.then(|| i.pointer.interact_pos()).flatten()
        });
        if let Some(at) = pressed {
            let layer = ui.ctx().layer_id_at(at);
            let over = |d: &Dock| d.is_shown() && layer == Some(d.layer());
            self.front = if over(&self.share_dock) {
                Some(Front::Share)
            } else if over(&self.join_dock) {
                Some(Front::Join)
            } else {
                None
            };
        }
        let shown = match self.front {
            Some(Front::Share) => self.share_dock.is_shown(),
            Some(Front::Join) => self.join_dock.is_shown(),
            None => false,
        };
        // A menu or dialog over the dock takes its own Esc.
        let covered = egui::Popup::is_any_open(ui.ctx())
            || ui.memory(egui::Memory::top_modal_layer).is_some();
        if !shown || covered || !ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            return;
        }
        match self.front.take() {
            Some(Front::Share) if self.people => {
                self.people = false;
                self.front = Some(Front::Share);
            }
            Some(Front::Share) => self.close_share(),
            Some(Front::Join) => self.join_dock.minimize(ctx.prefs()),
            None => {}
        }
        ui.ctx().request_repaint();
    }

    fn share_ui(&mut self, ui: &Ui, window: Rect, ctx: &AreaCtx<'_>) -> Rect {
        let mut content = ShareDock {
            share: &mut self.share,
            host: &mut self.host,
            people: &mut self.people,
            join: false,
        };
        let (rect, press) = self.share_dock.show(ui, ctx, window, &mut content);
        let join = content.join;
        match press {
            Some(Press::Close) => self.close_share(),
            Some(Press::Minimize) => {
                self.share_dock.minimize(ctx.prefs());
                self.people = false;
            }
            None => {}
        }
        if join {
            self.close_share();
            self.open_join(ctx);
            ui.ctx().request_repaint();
        }
        rect
    }

    fn join_ui(&mut self, ui: &Ui, window: Rect, ctx: &AreaCtx<'_>) -> Rect {
        let mut content = JoinDock {
            join: &mut self.join,
            close: false,
            focus: &mut self.focus_link,
        };
        let (rect, press) = self.join_dock.show(ui, ctx, window, &mut content);
        if content.close || press == Some(Press::Close) {
            self.join.close(ctx);
            self.join_dock.close();
        } else if press == Some(Press::Minimize) {
            self.join_dock.minimize(ctx.prefs());
        }
        rect
    }
}

impl Area for RemoteArea {
    fn id(&self) -> AreaId {
        AreaId::Remote
    }

    /// The panel of remote agents is another unit's; sharing is one press away from it.
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        ui.label("Remote agents are not in this app yet. Sharing this session is.");
        ui.add_space(8.0);
        if ui
            .add(Button::new("Open Session Share").icon("shareLive"))
            .clicked()
        {
            ctx.raise(ShellEvent::of(OpenShare));
        }
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if event.get::<OpenShare>().is_some() {
            self.open_share(ctx);
        }
    }

    fn docks_ui(&mut self, ui: &mut Ui, window: Rect, ctx: &AreaCtx<'_>) -> Vec<Rect> {
        self.land(ctx);
        let mut due = self.phone.tick(ui, ctx);
        if ctx.engine().is_running() {
            due = [due, self.poll(ui, ctx)]
                .into_iter()
                .flatten()
                .reduce(f64::min);
        }
        due = [due, self.join.land(ctx)]
            .into_iter()
            .flatten()
            .reduce(f64::min);
        if let Some(due) = due {
            let wait = Duration::from_secs_f64((due - ctx.time()).max(0.0));
            ui.ctx().request_repaint_after(wait);
        }
        if is_live(ui.ctx()) != self.share.live() {
            ui.data_mut(|d| d.insert_temp(live_id(), self.share.live()));
            ui.ctx().request_repaint();
        }
        if phone::capturing(ui.ctx()) {
            return Vec::new();
        }
        self.keys(ui, ctx);
        self.share_dock.give_back(ui.ctx());
        let mut drawn = Vec::new();
        if self.share_dock.is_shown() {
            drawn.push(self.share_ui(ui, window, ctx));
        }
        if self.join_dock.is_shown() {
            drawn.push(self.join_ui(ui, window, ctx));
        }
        drawn
    }

    fn status_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.join_dock.is_minimized() {
            let look = Pill {
                name: "Restore the watched session",
                tip: "Watching a shared session",
                icon: Some("eye"),
                live: self.join.is_linked(),
                count: None,
            };
            if dock::pill(ui, &look).clicked() {
                self.join_dock.open(ctx.prefs());
                self.front = Some(Front::Join);
                ui.ctx().request_repaint();
            }
        }
        if self.share_dock.is_minimized() {
            let look = Pill {
                name: "Restore Session Share",
                tip: "Session Share",
                icon: None,
                live: self.share.live(),
                count: Some(self.share.guests().len()),
            };
            if dock::pill(ui, &look).clicked() {
                self.open_share(ctx);
                ui.ctx().request_repaint();
            }
        }
    }
}
