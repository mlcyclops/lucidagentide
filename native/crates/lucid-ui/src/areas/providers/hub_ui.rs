// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Drawing of the Provider Hub (`app.ts` `openProviderHub`, styles `.provhub*`): sections of
//! same-size tiles, the ACKNOWLEDGE gate of the open-weight section, and the tile accordion with
//! its key field (Save, Clear) and OAuth Connect / Log out. Engine replies land in an inbox behind
//! an `Arc<Mutex<_>>` and are read on the next frame.

use std::sync::{Arc, Mutex, PoisonError};

use egui::text::LayoutJob;
use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Key, Layout, Margin, RichText, Role, ScrollArea,
    Sense, Stroke, TextFormat, Ui, WidgetInfo, vec2,
};
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, one_line_label, secret_field, text_field,
};

use super::auth::{AuthStatus, ProviderAuth};
use super::hub::{HubOpts, HubProvider, HubSection, HubSectionKey, build_hub_sections, tile_badge};
use super::json::{self, Value};
use crate::areas::{AreaCtx, EngineCall, EngineError};

/// The heading.
pub const TITLE: &str = "Connect a provider";
/// The line under the heading.
pub const SUBTITLE: &str = "Sign in with a subscription (OAuth) or paste an API key. Models appear in the picker automatically.";
/// The word that unlocks the open-weight section.
pub const ACK_WORD: &str = "ACKNOWLEDGE";
/// Accessible name and placeholder of the acknowledgment field.
pub const ACK_FIELD: &str = "Type ACKNOWLEDGE to reveal";
/// The warning over the acknowledgment field.
pub const OPEN_WARNING: &str = "Open-weight & non-U.S. providers - DeepSeek, Kimi/Moonshot, Qwen, GLM (Z.AI), MiniMax, Groq, OpenRouter. These route to third-party or non-U.S. servers (or aggregate many origins) with no U.S. data-sovereignty guarantee; review each provider's terms before use.";
/// The danger toast of a key the vault refused (`app.ts` `KEY_NOT_SAVED`).
pub const KEY_NOT_SAVED: &str = "The OS vault could not store it, so nothing was saved. Check that you are signed in to this account's keychain, then try again.";

/// Narrowest tile, as `.provhub-grid` `minmax(230px,1fr)`.
const TILE_MIN_W: f32 = 230.0;
/// Gap between tiles.
const GAP: f32 = 8.0;
/// Tile height (10px padding around a 12.5px line).
const TILE_H: f32 = 38.0;

/// What `/api/auth` gave.
#[derive(Debug, Clone, PartialEq)]
enum Load {
    Idle,
    Loading,
    Ready(AuthStatus),
    NotRunning,
    Failed(String),
}

/// A reply landed off-frame.
#[derive(Debug)]
enum Msg {
    Auth(Result<AuthStatus, String>, Started),
    Ack(Result<bool, String>, AckFrom),
    Saved {
        env: String,
        ok: Result<(), String>,
        cleared: Cleared,
    },
    OauthStarted(Result<OauthStart, String>),
    LoggedOut(Result<(), String>),
}

/// Whether an auth load failure means the engine is not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Started {
    Yes,
    No,
}

/// Whether a key post was the Clear button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cleared {
    Yes,
    No,
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// The hub's state across frames.
#[derive(Debug)]
pub struct HubUi {
    auth: Load,
    ack: bool,
    ack_text: String,
    open_tile: Option<String>,
    key_text: String,
    inbox: Inbox,
}

impl Default for HubUi {
    fn default() -> Self {
        Self::new()
    }
}

/// The `data` of an `{ok, data, error}` reply, or a short reason.
fn reply_data(res: Result<String, EngineError>) -> Result<Value, String> {
    let body = res.map_err(|e| e.to_string())?;
    let v = json::parse(&body).map_err(|e| format!("unreadable reply: {e}"))?;
    if v.get("ok").and_then(Value::bool) == Some(true) {
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(v
            .get("error")
            .and_then(Value::str)
            .unwrap_or("the engine refused the request")
            .to_owned())
    }
}

impl HubUi {
    /// A hub that loads on its first frame.
    pub fn new() -> Self {
        Self {
            auth: Load::Idle,
            ack: false,
            ack_text: String::new(),
            open_tile: None,
            key_text: String::new(),
            inbox: Arc::default(),
        }
    }

    fn sink(&self) -> impl Fn(Msg) + Send + 'static {
        let inbox = Arc::clone(&self.inbox);
        move |m| {
            inbox.lock().unwrap_or_else(PoisonError::into_inner).push(m);
        }
    }

    fn load(&mut self, ctx: &AreaCtx<'_>) {
        if self.auth == Load::Idle {
            self.auth = Load::Loading;
        }
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/auth"),
            Box::new(move |res| {
                let started = if matches!(res, Err(EngineError::NotStarted)) {
                    Started::No
                } else {
                    Started::Yes
                };
                push(Msg::Auth(
                    reply_data(res).map(|d| AuthStatus::from_json(&d)),
                    started,
                ));
            }),
        );
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/thirdparty-ack"),
            Box::new(move |res| push(Msg::Ack(ack_reply(res), AckFrom::Load))),
        );
    }

    fn set_ack(&self, ctx: &AreaCtx<'_>, on: Ack) {
        let push = self.sink();
        let body = format!("{{\"acknowledge\":{}}}", on == Ack::On);
        ctx.engine().call(
            EngineCall::post("/api/thirdparty-ack", body),
            Box::new(move |res| push(Msg::Ack(ack_reply(res), AckFrom::Post))),
        );
    }

    fn save_key(&self, ctx: &AreaCtx<'_>, env: &str, key: &str, cleared: Cleared) {
        let push = self.sink();
        let env_owned = env.to_owned();
        let body = format!(
            "{{\"env\":{},\"key\":{}}}",
            json::escape(env),
            json::escape(key)
        );
        ctx.engine().call(
            EngineCall::post("/api/auth/key", body),
            Box::new(move |res| {
                push(Msg::Saved {
                    env: env_owned,
                    ok: reply_data(res).map(|_| ()),
                    cleared,
                });
            }),
        );
    }

    fn oauth(&self, ctx: &AreaCtx<'_>, oauth_id: &str) {
        let push = self.sink();
        let body = format!("{{\"oauthId\":{}}}", json::escape(oauth_id));
        ctx.engine().call(
            EngineCall::post("/api/auth/oauth", body),
            Box::new(move |res| {
                push(Msg::OauthStarted(reply_data(res).map(|d| {
                    OauthStart {
                        url: d
                            .get("url")
                            .and_then(Value::str)
                            .and_then(external_http_url),
                        output: d
                            .get("output")
                            .and_then(Value::str)
                            .unwrap_or_default()
                            .chars()
                            .take(160)
                            .collect(),
                    }
                })));
            }),
        );
    }

    fn logout(&self, ctx: &AreaCtx<'_>, oauth_id: &str) {
        let push = self.sink();
        let body = format!("{{\"oauthId\":{}}}", json::escape(oauth_id));
        ctx.engine().call(
            EngineCall::post("/api/auth/logout", body),
            Box::new(move |res| push(Msg::LoggedOut(reply_data(res).map(|_| ())))),
        );
    }

    /// Applies landed replies; true when auth should be fetched again.
    fn drain(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) -> bool {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let mut refresh = false;
        for m in msgs {
            match m {
                Msg::Auth(Ok(a), _) => self.auth = Load::Ready(a),
                Msg::Auth(Err(_), Started::No) => self.auth = Load::NotRunning,
                Msg::Auth(Err(why), Started::Yes) => {
                    // A failed background refresh keeps the last good status.
                    if !matches!(self.auth, Load::Ready(_)) {
                        self.auth = Load::Failed(why);
                    }
                }
                Msg::Ack(Ok(on), _) => {
                    self.ack = on;
                    self.ack_text.clear();
                }
                Msg::Ack(Err(why), from) => {
                    // app.ts: `!!(await bridge.setThirdPartyAck(..))?.acknowledged` reads a failure as false.
                    self.ack = false;
                    if from == AckFrom::Post {
                        ctx.toast(
                            ToastOpts::new("Couldn't change the acknowledgment", why)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        );
                    }
                }
                Msg::Saved { env, ok, cleared } => {
                    refresh = true;
                    match (ok, cleared) {
                        (Ok(()), Cleared::No) => ctx.toast(
                            ToastOpts::new(
                                format!("{env} saved"),
                                "Stored on this machine and passed to omp. New turns use it.",
                            )
                            .timeout(2800.0),
                        ),
                        (Ok(()), Cleared::Yes) => {}
                        (Err(_), _) => ctx.toast(
                            ToastOpts::new(format!("{env} not saved"), KEY_NOT_SAVED)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        ),
                    }
                }
                Msg::OauthStarted(Ok(start)) => {
                    refresh = true;
                    let desc = if let Some(url) = &start.url {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                        "A sign-in page should have opened. The model list updates automatically once you finish."
                            .to_owned()
                    } else if start.output.is_empty() {
                        "Follow omp's prompt in the GUI server window.".to_owned()
                    } else {
                        start.output
                    };
                    ctx.toast(
                        ToastOpts::new("Finish signing in in your browser", desc).timeout(6000.0),
                    );
                }
                Msg::OauthStarted(Err(why)) => ctx.toast(
                    ToastOpts::new("Sign-in did not start", why)
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                ),
                Msg::LoggedOut(res) => {
                    refresh = true;
                    if let Err(why) = res {
                        ctx.toast(
                            ToastOpts::new("Log out failed", why)
                                .tone(ToastTone::Danger)
                                .timeout(6000.0),
                        );
                    }
                }
            }
        }
        refresh
    }

    /// Draws the hub.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if self.auth == Load::Idle {
            self.load(ctx);
        }
        if self.drain(ui, ctx) {
            self.load(ctx);
        }
        if self.open_tile.is_some() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.close_tile();
        }
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);

        ui.label(RichText::new(TITLE).size(18.0).strong().color(col("txt")));
        ui.label(RichText::new(SUBTITLE).size(12.5).color(col("txt-2")));
        ui.separator();

        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                match &self.auth {
                    Load::Idle | Load::Loading => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            one_line_label(ui, "Loading providers");
                        });
                        return;
                    }
                    Load::NotRunning => {
                        one_line_label(ui, "The engine is not running, so providers cannot load.");
                        if button(ui, "Retry").clicked() {
                            self.auth = Load::Loading;
                            self.load(ctx);
                        }
                        return;
                    }
                    Load::Failed(why) => {
                        let why = why.clone();
                        ui.label(
                            RichText::new(format!("Couldn't load providers: {why}"))
                                .color(col("red")),
                        );
                        if button(ui, "Retry").clicked() {
                            self.auth = Load::Loading;
                            self.load(ctx);
                        }
                        return;
                    }
                    Load::Ready(_) => {}
                }
                let Load::Ready(auth) = &self.auth else {
                    return;
                };
                let sections = build_hub_sections(
                    Some(auth),
                    HubOpts {
                        third_party_ack: self.ack,
                    },
                );
                let mut act = None;
                for sec in &sections {
                    self.section(ui, ctx, sec, &mut act);
                    ui.add_space(16.0);
                }
                if let Some(a) = act {
                    self.act(ctx, a);
                }
            });
    }

    fn close_tile(&mut self) {
        self.open_tile = None;
        self.key_text.clear();
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, a: Action) {
        match a {
            Action::Toggle(id) => {
                let opening = self.open_tile.as_deref() != Some(id.as_str());
                self.close_tile();
                if opening {
                    self.open_tile = Some(id);
                }
            }
            Action::Reveal => {
                if self.ack_text.trim() == ACK_WORD {
                    self.set_ack(ctx, Ack::On);
                } else {
                    ctx.toast(
                        ToastOpts::new(
                            "Type ACKNOWLEDGE",
                            "Confirm you accept the third-party / non-U.S. data risk.",
                        )
                        .timeout(3000.0),
                    );
                }
            }
            Action::Relock => self.set_ack(ctx, Ack::Off),
            Action::Save(env) => {
                let key = self.key_text.trim().to_owned();
                if key.is_empty() {
                    ctx.toast(
                        ToastOpts::new("Nothing to save", "Paste a key first.")
                            .tone(ToastTone::Warn)
                            .timeout(2000.0),
                    );
                    return;
                }
                self.key_text.clear();
                self.save_key(ctx, &env, &key, Cleared::No);
            }
            Action::Clear(env) => self.save_key(ctx, &env, "", Cleared::Yes),
            Action::Connect(id) => self.oauth(ctx, &id),
            Action::Logout(id) => self.logout(ctx, &id),
        }
    }

    fn section(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        sec: &HubSection,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(sec.title)
                    .size(12.5)
                    .strong()
                    .color(col("txt")),
            );
            ui.add(
                egui::Label::new(RichText::new(sec.subtitle).size(11.0).color(col("txt-3")))
                    .truncate(),
            );
            if sec.key == HubSectionKey::Open && !sec.locked {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.link("Re-lock").clicked() {
                        *act = Some(Action::Relock);
                    }
                });
            }
        });
        ui.add_space(6.0);
        if sec.key == HubSectionKey::Open && sec.locked {
            Frame::new()
                .fill(col("red").gamma_multiply(0.12))
                .stroke(Stroke::new(1.0, col("red").gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(9))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(OPEN_WARNING).size(12.0).color(col("txt")));
                });
            ui.add_space(9.0);
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 70.0).max(120.0);
                ui.scope(|ui| {
                    ui.set_width(w);
                    ui.spacing_mut().text_edit_width = w;
                    let r = text_field(ui, &mut self.ack_text, ACK_FIELD);
                    if self.ack_text.is_empty() {
                        ui.painter().text(
                            r.rect.left_center() + vec2(6.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            ACK_FIELD,
                            FontId::proportional(12.5),
                            col("txt-4"),
                        );
                    }
                });
                let ok = self.ack_text.trim() == ACK_WORD;
                if ui.add_enabled(ok, egui::Button::new("Reveal")).clicked() {
                    *act = Some(Action::Reveal);
                }
            });
            return;
        }
        if sec.providers.is_empty() {
            ui.label(RichText::new("none available").color(col("txt-3")));
            return;
        }
        let avail = ui.available_width();
        let cols = (((avail + GAP) / (TILE_MIN_W + GAP)).floor()).max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::as_conversions,
            reason = "a small positive column count"
        )]
        let n = cols as usize;
        let tile_w = (avail - GAP * (cols - 1.0)) / cols;
        let mut row: Vec<&HubProvider> = Vec::with_capacity(n);
        let flush = |ui: &mut Ui, row: &mut Vec<&HubProvider>, act: &mut Option<Action>| {
            if row.is_empty() {
                return;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for hp in row.drain(..) {
                    if tile(ui, ctx, hp, tile_w, Open::No).clicked() {
                        *act = Some(Action::Toggle(hp.id.clone()));
                    }
                }
            });
            ui.add_space(GAP);
        };
        for hp in &sec.providers {
            if self.open_tile.as_deref() == Some(hp.id.as_str()) {
                flush(ui, &mut row, act);
                self.open_item(ui, ctx, hp, avail, act);
                ui.add_space(GAP);
            } else {
                row.push(hp);
                if row.len() == n {
                    flush(ui, &mut row, act);
                }
            }
        }
        flush(ui, &mut row, act);
    }

    fn open_item(
        &mut self,
        ui: &mut Ui,
        ctx: &AreaCtx<'_>,
        hp: &HubProvider,
        w: f32,
        act: &mut Option<Action>,
    ) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let Load::Ready(auth) = &self.auth else {
            return;
        };
        let Some(pa): Option<ProviderAuth> = auth.all().find(|x| x.id == hp.id).cloned() else {
            return;
        };
        Frame::new()
            .fill(col("bg-2"))
            .stroke(Stroke::new(1.0, col("accent")))
            .corner_radius(CornerRadius::same(11))
            .show(ui, |ui| {
                ui.set_width(w);
                if tile(ui, ctx, hp, w, Open::Yes).clicked() {
                    *act = Some(Action::Toggle(hp.id.clone()));
                }
                Frame::new()
                    .inner_margin(Margin::symmetric(11, 8))
                    .show(ui, |ui| {
                        if pa.can_oauth {
                            ui.horizontal(|ui| {
                                if pa.oauth_active {
                                    let who = pa.oauth_identity.as_deref().unwrap_or("connected");
                                    ui.label(RichText::new(who).color(col("green-txt")));
                                    if button(ui, "Disconnect").clicked() {
                                        *act = Some(Action::Logout(pa.oauth_id.clone()));
                                    }
                                } else if button(ui, "Connect via OAuth").clicked() {
                                    *act = Some(Action::Connect(pa.oauth_id.clone()));
                                }
                            });
                        }
                        if !pa.env.is_empty() {
                            if pa.can_oauth {
                                ui.add_space(8.0);
                            }
                            let hint = if pa.key_set {
                                format!(
                                    "saved \u{2022}\u{2022}{} - type to replace",
                                    pa.key_last4.as_deref().unwrap_or("")
                                )
                            } else {
                                format!("Paste {}\u{2026}", pa.env)
                            };
                            ui.horizontal(|ui| {
                                ui.spacing_mut().text_edit_width =
                                    (ui.available_width() - 130.0).max(120.0);
                                let r = secret_field(ui, &mut self.key_text, &pa.env);
                                if self.key_text.is_empty() {
                                    ui.painter().text(
                                        r.rect.left_center() + vec2(6.0, 0.0),
                                        egui::Align2::LEFT_CENTER,
                                        &hint,
                                        FontId::proportional(12.5),
                                        col("txt-4"),
                                    );
                                }
                                if button(ui, "Save").clicked() {
                                    *act = Some(Action::Save(pa.env.clone()));
                                }
                                if pa.key_set && button(ui, "Clear").clicked() {
                                    *act = Some(Action::Clear(pa.env.clone()));
                                }
                            });
                        }
                    });
            });
    }
}

/// What `/api/auth/oauth` started: a safe sign-in URL, else the broker's first 160 chars.
#[derive(Debug)]
struct OauthStart {
    url: Option<String>,
    output: String,
}

/// `navigation_policy.ts` `externalHttpUrl`: only an http(s) URL with a host and no user info
/// leaves the app.
fn external_http_url(v: &str) -> Option<String> {
    let lower = v.get(..8).unwrap_or(v).to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &v[8..]
    } else if lower.starts_with("http://") {
        &v[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once(':').map_or(authority, |(h, _)| h);
    (!host.is_empty() && !authority.contains('@') && !v.chars().any(char::is_whitespace))
        .then(|| v.to_owned())
}

#[cfg(test)]
mod tests {
    use super::external_http_url;

    #[test]
    fn only_http_urls_with_a_host_open() {
        assert!(external_http_url("https://auth.openai.com/x?y=1").is_some());
        assert!(external_http_url("HTTP://localhost:1455/cb").is_some());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "https://",
            "https://u:p@h.com",
            "ftp://h",
        ] {
            assert_eq!(external_http_url(bad), None, "{bad}");
        }
    }
}

/// Which call an acknowledgment reply answers; only a failed POST toasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AckFrom {
    Load,
    Post,
}

/// Whether a tile is the open one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Yes,
    No,
}

/// The acknowledgment to post.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ack {
    On,
    Off,
}

/// A click to act on after the frame's drawing.
#[derive(Debug)]
enum Action {
    Toggle(String),
    Reveal,
    Relock,
    Save(String),
    Clear(String),
    Connect(String),
    Logout(String),
}

fn ack_reply(res: Result<String, EngineError>) -> Result<bool, String> {
    reply_data(res).map(|d| d.get("acknowledged").is_some_and(Value::truthy))
}

/// One tile: the name on one ellipsized line, the badge, a chevron. A button named after the
/// provider for screen readers.
fn tile(ui: &mut Ui, ctx: &AreaCtx<'_>, hp: &HubProvider, w: f32, open: Open) -> egui::Response {
    let p = ctx.palette();
    let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, TILE_H), Sense::click());
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &hp.name));
    let painter = ui.painter_at(rect);
    if open == Open::No {
        let stroke = if resp.hovered() {
            col("line-strong")
        } else {
            col("line")
        };
        painter.rect(
            rect,
            CornerRadius::same(11),
            if resp.hovered() {
                col("bg-3")
            } else {
                col("bg-2")
            },
            Stroke::new(1.0, stroke),
            egui::StrokeKind::Inside,
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(11), col("bg-3"));
    }
    let badge = tile_badge(hp, 0);
    let badge_txt = badge.text.to_uppercase();
    let badge_col = if badge.ok {
        col("green-txt")
    } else {
        col("txt-4")
    };
    let chev = painter.layout_no_wrap(
        if open == Open::Yes { "v" } else { ">" }.to_owned(),
        FontId::proportional(14.0),
        col("txt-4"),
    );
    let badge_g = painter.layout_no_wrap(badge_txt, FontId::proportional(9.5), badge_col);
    let pad = 11.0;
    let gap = 9.0;
    let right = rect.right() - pad;
    let chev_x = right - chev.size().x;
    let badge_x = chev_x - gap - badge_g.size().x;
    let name_w = (badge_x - gap - (rect.left() + pad)).max(10.0);
    let mut job = LayoutJob::single_section(
        hp.name.clone(),
        TextFormat::simple(FontId::proportional(12.5), col("txt")),
    );
    job.wrap.max_width = name_w;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let name_g = painter.layout_job(job);
    let elided = name_g.elided;
    let cy = rect.center().y;
    painter.galley(
        egui::pos2(rect.left() + pad, cy - name_g.size().y / 2.0),
        name_g,
        col("txt"),
    );
    painter.galley(
        egui::pos2(badge_x, cy - badge_g.size().y / 2.0),
        badge_g,
        badge_col,
    );
    painter.galley(
        egui::pos2(chev_x, cy - chev.size().y / 2.0),
        chev,
        col("txt-4"),
    );
    if elided {
        resp.on_hover_text(hp.name.clone())
    } else {
        resp
    }
}
