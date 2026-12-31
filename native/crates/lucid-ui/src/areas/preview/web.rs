// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A page, drawing, PDF or approved site in the system web view (`loadPreview`, `applyDeviceScale`,
//! `notePreviewContent`): fetching it, laying it out, and reading what it reports. Everything a page
//! sends is untrusted.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Align2, Color32, EmbeddedView, FontId, Ui, Vec2};
use lucid_api::knowledge::encode_uri_component;
use lucid_base::url_policy::external_http_url;
use lucid_webview::message::LucidMessage;
use lucid_webview::sandbox::{LOCAL_SERVER_SANDBOX, PREVIEW_SANDBOX};
use lucid_webview::views::{Event, Layout, Source, View, Views};
use serde_json::{Map, Value};

use super::desktop::place_of;
use super::device::{self, Device};
use super::doc::Loaded;
use super::pick::Shown;
use super::view::Picture;
use super::{Inbox, gate, notice};
use crate::areas::{AreaCtx, EngineCall, EngineError};
use crate::preview_curtain::CurtainProbe;
use crate::preview_tabs::PreviewKind;
use crate::preview_zoom::{PreviewContentSize, PreviewLayout, ZoomMode, preview_layout};

/// A page sized by its frame grows with it: stop following after this many times.
const GROWS_MAX: u8 = 3;
/// Shown where the page is while a menu or message covers part of it (ADR-R002, rule 3).
const COVERED: &str = "The page comes back when nothing covers it.";

/// The answers to the probe and to the document itself.
type Both = (
    Option<Result<CurtainProbe, EngineError>>,
    Option<Result<String, EngineError>>,
);

/// Fetches the document at `target` into `inbox`.
pub(super) fn fetch(target: &str, kind: PreviewKind, ctx: &AreaCtx<'_>, inbox: &Inbox) {
    if kind == PreviewKind::Pdf {
        let reply_to = Arc::clone(inbox);
        ctx.engine().call(
            EngineCall::get(lucid_api::workspace::preview_file_path(target)),
            Box::new(move |r| {
                put(
                    &reply_to,
                    r.map_or_else(|e| failed(&e), |b| super::doc::pdf(&b)),
                );
            }),
        );
        return;
    }
    let mime = if kind == PreviewKind::Svg {
        "image/svg+xml"
    } else {
        "text/html; charset=utf-8"
    };
    // The served document says so itself when it could not be read, so the probe is asked too: only
    // with both is it the page.
    let both = Arc::new(Mutex::new(Both::default()));
    let settle = {
        let (both, inbox) = (Arc::clone(&both), Arc::clone(inbox));
        Arc::new(move || {
            let mut got = both.lock().unwrap_or_else(PoisonError::into_inner);
            if got.0.is_none() || got.1.is_none() {
                return;
            }
            let (Some(probe), Some(body)) = std::mem::take(&mut *got) else {
                return;
            };
            put(
                &inbox,
                match (probe, body) {
                    (Err(e), _) | (_, Err(e)) => failed(&e),
                    (Ok(p), Ok(_)) if !p.resolves => Loaded::Message(format!(
                        "Can't preview this file - {}.",
                        p.error.as_deref().unwrap_or("the engine did not say why")
                    )),
                    (Ok(p), Ok(_)) if p.bytes == Some(0) => {
                        Loaded::Message("There is nothing to show - the file is empty.".to_owned())
                    }
                    (Ok(_), Ok(body)) => Loaded::Page(Source::Document {
                        mime,
                        body: body.into_bytes(),
                        sandbox: Some(PREVIEW_SANDBOX),
                    }),
                },
            );
        })
    };
    let query = encode_uri_component(target);
    let (to, done) = (Arc::clone(&both), Arc::clone(&settle));
    ctx.engine().call(
        EngineCall::get(format!("/api/preview/probe?path={query}")),
        Box::new(move |r| {
            let probe = r.and_then(|b| {
                gate::read(&b)
                    .ok_or_else(|| EngineError::Failed("the answer is unreadable".to_owned()))
            });
            to.lock().unwrap_or_else(PoisonError::into_inner).0 = Some(probe);
            done();
        }),
    );
    ctx.engine().call(
        EngineCall::get(format!("/api/preview/serve?path={query}")),
        Box::new(move |r| {
            both.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(r);
            settle();
        }),
    );
}

/// What a site the egress rules do not allow gets.
pub(super) fn not_approved(url: &str) -> Loaded {
    Loaded::Message(format!(
        "Remote site not approved for preview: {url}. Ask the agent to visit it - you'll get an \
         egress approval prompt, then it can preview here."
    ))
}

/// Asks the engine whether the site at `url` is approved, and loads it if so (`canPreviewRemote`).
pub(super) fn fetch_remote(url: &str, ctx: &AreaCtx<'_>, inbox: &Inbox) {
    let shown = url.to_owned();
    let refused = not_approved;
    let Some(address) = external_http_url(url).filter(|u| u.starts_with("https://")) else {
        put(inbox, refused(url));
        return;
    };
    let reply_to = Arc::clone(inbox);
    ctx.engine().call(
        EngineCall::get(format!(
            "/api/preview/egress-check?url={}",
            encode_uri_component(url)
        )),
        Box::new(move |r| {
            let allowed = r.ok().and_then(|b| {
                let reply: Value = serde_json::from_str(&b).ok()?;
                (reply.get("ok")? == &Value::Bool(true)).then_some(())?;
                reply.get("data")?.get("allow")?.as_bool()
            });
            put(
                &reply_to,
                match allowed {
                    Some(true) => Loaded::Page(Source::Remote {
                        url: address,
                        sandbox: PREVIEW_SANDBOX,
                    }),
                    Some(false) => refused(&shown),
                    None => Loaded::Message(format!("Couldn't check egress approval for {shown}.")),
                },
            );
        }),
    );
}

fn failed(e: &EngineError) -> Loaded {
    Loaded::Message(format!("Can't preview this file - {e}."))
}

fn put(inbox: &Inbox, loaded: Loaded) {
    *inbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(loaded);
}

fn is_local(source: &Source) -> bool {
    matches!(source, Source::Remote { sandbox, .. } if *sandbox == LOCAL_SERVER_SANDBOX)
}

/// Who asked for a photograph of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum For {
    /// "Screenshot -> chat".
    Chat,
    /// The agent's `preview_screenshot`.
    Agent,
    /// The still that markup is drawn on.
    Markup,
    /// The element the user picked.
    Pick,
}

/// What a page had to say that concerns the panel.
#[derive(Debug)]
pub(super) enum Signal {
    /// It finished loading.
    Loaded,
    /// The host closed it.
    Closed,
    /// It could not be started.
    Failed(String),
    /// Ctrl/Meta+wheel (or the plain wheel while "Wheel zoom" is on), in DOM pixels.
    Wheel(f64),
    /// Escape was pressed in it.
    Escape,
    /// The answer to an inspect command.
    Answer(String, Value),
    /// A photograph.
    Shot(For, Result<Vec<u8>, String>),
    /// A link was pressed: the message, still to be checked.
    Link(LucidMessage),
    /// A link to a file beside the page was pressed, which is not followed: its `href`, for showing only.
    LocalLink(String),
    /// An element was picked: the page's words about it, and where our frame shows it.
    Picked(Value, Shown),
    /// Esc was pressed in the page while picking.
    PickExit,
    /// Ctrl+Shift+C was pressed in the frame around the page.
    PickToggle,
    /// The page sent a message larger than the view takes.
    TooLarge,
    /// An address other than the one the panel loaded was not opened.
    Refused,
    /// The text the view copied, which only the window can put on the clipboard for itself.
    Copied(String),
}

/// One page in its web view.
#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent flags")]
pub(super) struct WebPage {
    pub(super) view: View,
    /// It is of a server on this computer.
    pub(super) local: bool,
    content: Option<PreviewContentSize>,
    grows: u8,
    pan: bool,
    /// The page said it has loaded; what is posted before that is lost.
    pub(super) loaded: bool,
    /// It went somewhere else and was held.
    pub(super) refused: bool,
    /// The sound setting the view was told.
    muted: Option<bool>,
    shots: VecDeque<For>,
    /// What went wrong in the page.
    pub(super) notice: Option<notice::Notice>,
    /// The still that is drawn on; egui cannot draw over the live page.
    pub(super) still: Option<Picture>,
}

impl WebPage {
    pub(super) fn open(views: &Views, source: Source) -> Self {
        let local = is_local(&source);
        Self::on(views.open(source), local)
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "whether it is of a server on this computer"
    )]
    fn on(view: View, local: bool) -> Self {
        Self {
            view,
            local,
            content: None,
            grows: 0,
            pan: false,
            loaded: false,
            refused: false,
            muted: None,
            shots: VecDeque::new(),
            notice: None,
            still: None,
        }
    }

    /// Shows `source` in the web view that already runs.
    pub(super) fn load(self, source: Source) -> Self {
        let (mut view, pan, local) = (self.view, self.pan, is_local(&source));
        view.load(source);
        // The view keeps its layer for moving across a load.
        Self {
            pan,
            ..Self::on(view, local)
        }
    }

    /// Turns the page's sound off or on; nothing is sent when it already is so.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub(super) fn mute(&mut self, on: bool) {
        if self.muted != Some(on) {
            self.muted = Some(on);
            self.view.mute(on);
        }
    }

    /// Asks for a photograph.
    pub(super) fn shoot(&mut self, who: For) {
        if !self.shots.contains(&who) {
            self.shots.push_back(who);
            self.view.shot();
        }
    }

    /// Reads what the page sent since the last frame.
    pub(super) fn signals(&mut self) -> Vec<Signal> {
        let mut out = Vec::new();
        for event in self.view.events() {
            out.extend(match event {
                Event::Loaded => Some(Signal::Loaded),
                Event::Closed => Some(Signal::Closed),
                Event::Failed(why) => Some(Signal::Failed(why)),
                Event::Shot(png) => self.shots.pop_front().map(|who| Signal::Shot(who, png)),
                Event::Message(m) => self.message(m),
                _ => None,
            });
        }
        out
    }

    fn message(&mut self, mut m: LucidMessage) -> Option<Signal> {
        match m.kind.as_str() {
            "preview-zoom-ready" => {
                self.content = None;
                self.grows = 0;
                None
            }
            "preview-size" => {
                self.note_size(&m.fields);
                None
            }
            "preview-zoom-wheel" => {
                let delta = m.fields.get("deltaY")?.as_f64().filter(|d| *d != 0.0)?;
                let unit = match m.fields.get("deltaMode")?.as_u64()? {
                    0 => 1.0,
                    1 => 16.0,
                    2 => 120.0,
                    _ => return None,
                };
                Some(Signal::Wheel(delta * unit))
            }
            "host-escape" => Some(Signal::Escape),
            "host-pick" => Some(Signal::PickToggle),
            "host-too-large" => Some(Signal::TooLarge),
            "host-refused" => Some(Signal::Refused),
            "copied" => Some(Signal::Copied(m.fields.get("text")?.as_str()?.to_owned())),
            "pick-exit" => Some(Signal::PickExit),
            "pick-select" => {
                let shown = Shown::of(m.fields.get("shown").unwrap_or(&Value::Null));
                let detail = m.fields.remove("detail").unwrap_or_default();
                Some(Signal::Picked(detail, shown))
            }
            "inspect-result" => {
                let id = m.fields.get("id")?.as_str()?.to_owned();
                let result = m.fields.remove("result").unwrap_or_default();
                Some(Signal::Answer(id, result))
            }
            "preview-external-link" => Some(Signal::Link(m)),
            "preview-local-link" => {
                let href = m.fields.get("href")?.as_str()?;
                Some(Signal::LocalLink(href.chars().take(120).collect()))
            }
            "preview-health" => {
                self.notice = notice::Notice::of(&m.fields);
                None
            }
            _ => None,
        }
    }

    /// `notePreviewContent`: only what overflows its frame has a size of its own, and the largest seen
    /// counts, since a frame widened to it no longer overflows.
    fn note_size(&mut self, f: &Map<String, Value>) {
        let num = |k: &str| f.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let (vw, vh) = (num("vw"), num("vh"));
        if vw < 40.0 || vh < 40.0 {
            return;
        }
        let fixed = f.get("fixed") == Some(&Value::Bool(true));
        let over = |size: f64, room: f64| if size > room + 1.0 { size } else { 0.0 };
        let w = over(num("w"), vw);
        let h = if fixed { over(num("h"), vh) } else { 0.0 };
        let next = match self.content {
            None if w == 0.0 && h == 0.0 => return,
            None => PreviewContentSize { w, h, fixed },
            Some(was) => {
                let next = PreviewContentSize {
                    w: was.w.max(w),
                    h: was.h.max(h),
                    fixed: was.fixed || fixed,
                };
                if next.w <= was.w && next.h <= was.h {
                    return;
                }
                self.grows += 1;
                if self.grows > GROWS_MAX {
                    return;
                }
                next
            }
        };
        self.content = Some(next);
    }

    /// The frame and zoom in a panel of `room` without a device.
    pub(super) fn layout(&self, room: Vec2, mode: ZoomMode) -> PreviewLayout {
        preview_layout(f64::from(room.x), f64::from(room.y), self.content, mode)
    }

    /// Lays the page out for a panel of `room`.
    pub(super) fn lay_out(&mut self, room: Vec2, device: Device, mode: ZoomMode, ground: Color32) {
        let (width, height, zoom) = if let Some(size) = device.size() {
            let picked = match mode {
                ZoomMode::Manual(z) => z,
                _ => 1.0,
            };
            let fit = f64::from(device::scale(room, size, 1.0));
            (f64::from(size.x), f64::from(size.y), fit * picked)
        } else {
            let l = self.layout(room, mode);
            (l.stage_w, l.stage_h, l.zoom)
        };
        let [r, g, b, _] = ground.to_array();
        self.view.lay_out(Layout {
            width: width.round(),
            height: height.round(),
            zoom,
            device: device != Device::Desktop,
            ground: [r, g, b],
        });
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that every caller has as a bool"
    )]
    pub(super) fn pan(&mut self, on: bool) {
        if self.pan != on {
            self.pan = on;
            self.view.pan(on);
        }
    }

    /// Reserves the page's place, named `name`.
    pub(super) fn show(&self, ui: &mut Ui, name: &str, ink: Color32) {
        let room = ui.available_size();
        let place = ui.add(
            EmbeddedView::new(place_of(self.view.id()))
                .above()
                .size(room),
        );
        ui.ctx().accesskit_node_builder(place.id, |n| {
            n.set_role(Role::WebView);
            n.set_label(name);
        });
        ui.painter().text(
            place.rect.center(),
            Align2::CENTER_CENTER,
            COVERED,
            FontId::proportional(13.0),
            ink,
        );
    }
}
