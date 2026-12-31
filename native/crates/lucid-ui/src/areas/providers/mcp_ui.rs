// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Settings > Connectors: the "Quick connect" card (`app.ts` `secMcpQuick`, `mcpQuickTile`,
//! `mcpQuickConnect`) and the "MCP connectors" card (`app.ts` `secMcp` and its click handlers).
//! Engine replies land in an inbox behind an `Arc<Mutex<_>>` and are read on the next frame.

use std::sync::{Arc, Mutex, PoisonError};

use crate::areas::settings::form::clicked_once;
use egui::{
    Align, Color32, CornerRadius, Frame, Key, Margin, RichText, Role, ScrollArea, Stroke, Ui, vec2,
};
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, one_line_label, secret_field, text_field,
};
use serde_json::{Value, json};

use super::hub_ui::Typed;
use super::mcp_catalog::{
    MCP_OAUTH_HINT, McpAuth, McpCatalogEntry, McpCategory, McpTransport, catalog_entry_is_official,
    community_catalog, configured_for, normalize_org_catalog,
};
use crate::areas::{AreaCtx, EngineCall, EngineError};

/// The "Not offered" note of a tile that fails the official-domain check.
pub const NOT_OFFERED_NOTE: &str =
    "Not offered: its endpoint or docs page is not on a domain the vendor owns.";
/// The connectors empty state.
pub const MCP_EMPTY: &str =
    "No MCP servers yet. Add one below - it's handed to the agent via omp's native MCP support.";
/// The small print of a connect toast.
const META: &str = "omp owns the connection \u{b7} tool output is still scanned";
/// The connectors card note.
const MCP_NOTE: &str = "Auth + config only - omp owns the MCP connection (ADR-0020). The token is stored on this machine (git-ignored) and sent as an Authorization: Bearer header; MCP tool output is still scanned by the security gate. Enterprise IdP sign-in (Okta / Entra / GCP WIF) lands in P-MCP.2.";

/// Narrowest tile, as `.mcpq-grid`.
const TILE_MIN_W: f32 = 230.0;
/// Gap between tiles.
const GAP: f32 = 8.0;

/// A configured server as `/api/mcp` lists it (`McpServerStatus`); never the raw token.
#[derive(Debug, Clone, PartialEq)]
struct McpServer {
    id: String,
    name: String,
    transport: String,
    url: String,
    enabled: bool,
    has_token: bool,
    token_last4: String,
}

impl McpServer {
    fn from_json(v: &Value) -> Self {
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let b = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        Self {
            id: s("id"),
            name: s("name"),
            transport: s("transport"),
            url: s("url"),
            enabled: b("enabled"),
            has_token: b("hasToken"),
            token_last4: s("tokenLast4"),
        }
    }
}

/// What `/api/mcp` gave.
#[derive(Debug, Clone, PartialEq)]
enum Load {
    Loading,
    Ready(Vec<McpServer>),
    NotRunning,
    Failed(String),
}

/// The org list from `/api/managed`: its name and entries (empty = community catalog).
#[derive(Debug, Clone, Default)]
struct Managed {
    org_name: String,
    catalog: Vec<McpCatalogEntry>,
}

/// A reply landed off-frame.
#[derive(Debug)]
enum Msg {
    Servers(Result<Vec<McpServer>, String>, Started),
    Managed(Managed),
    QuickSaved {
        name: String,
        vendor_auth: McpAuth,
        ok: bool,
    },
    Changed,
}

/// Whether a load failure means the engine is not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Started {
    Yes,
    No,
}

type Inbox = Arc<Mutex<Vec<Msg>>>;

/// A click to act on after the frame's drawing.
#[derive(Debug)]
enum Action {
    Category(Option<McpCategory>),
    Connect(String),
    Manage,
    Docs(String),
    Toggle(String, bool),
    Remove(String),
    Add,
    Retry,
}

/// The token tile's field and the connect in flight.
#[derive(Debug, Default)]
struct TokenState {
    /// The token tile showing its field, or "".
    for_id: String,
    /// The field; cleared when posted.
    text: Typed,
    /// The entry whose connect is in flight.
    connecting: Option<String>,
    /// `/api/managed` has answered; until then the catalog may still be replaced.
    policy_in: bool,
    /// Focus the field on its first frame.
    focus: bool,
}

/// What a tile shows that depends on engine replies, worked out when they land.
#[derive(Debug, Clone, Copy)]
struct TileFacts {
    /// Passes the official-domain check.
    official: bool,
    /// Configured: `Some(enabled)`.
    conn: Option<bool>,
}

/// The MCP screen: Quick connect over MCP connectors.
#[derive(Debug)]
pub struct McpScreen {
    servers: Load,
    /// The pass it was last drawn in: a gap means another screen showed, and it reads again.
    seen: Option<u64>,
    managed: Managed,
    community: Vec<McpCatalogEntry>,
    category: Option<McpCategory>,
    tok: TokenState,
    /// One per entry of [`McpScreen::entries`], in order.
    facts: Vec<TileFacts>,
    jump: bool,
    form_name: String,
    form_url: String,
    form_sse: bool,
    form_token: Typed,
    inbox: Inbox,
}

impl Default for McpScreen {
    fn default() -> Self {
        Self::new()
    }
}

/// The `data` of an `{ok, data, error}` reply, or a short reason.
fn reply_data(res: Result<String, EngineError>) -> Result<Value, String> {
    let body = res.map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("unreadable reply: {e}"))?;
    if v.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(v.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("the engine refused the request")
            .to_owned())
    }
}

impl McpScreen {
    /// A screen that loads `/api/mcp` and `/api/managed` each time it opens.
    pub fn new() -> Self {
        let mut s = Self {
            servers: Load::Loading,
            seen: None,
            managed: Managed::default(),
            community: community_catalog(),
            category: None,
            tok: TokenState::default(),
            facts: Vec::new(),
            jump: false,
            form_name: String::new(),
            form_url: String::new(),
            form_sse: false,
            form_token: Typed::default(),
            inbox: Arc::default(),
        };
        s.refresh_facts();
        s
    }

    /// Recomputes the tile facts; called when the list or the servers change, not per frame.
    fn refresh_facts(&mut self) {
        let servers = match &self.servers {
            Load::Ready(s) => s.as_slice(),
            _ => &[],
        };
        let entries = if self.managed.catalog.is_empty() {
            &self.community
        } else {
            &self.managed.catalog
        };
        self.facts = entries
            .iter()
            .map(|e| TileFacts {
                official: catalog_entry_is_official(e),
                conn: configured_for(e, servers, |x| x.url.as_str()).map(|c| c.enabled),
            })
            .collect();
    }

    fn sink(&self) -> impl Fn(Msg) + Send + 'static {
        let inbox = Arc::clone(&self.inbox);
        move |m| inbox.lock().unwrap_or_else(PoisonError::into_inner).push(m)
    }

    fn load(&self, ctx: &AreaCtx<'_>) {
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/mcp"),
            Box::new(move |res| {
                let started = if matches!(res, Err(EngineError::NotStarted)) {
                    Started::No
                } else {
                    Started::Yes
                };
                let list = reply_data(res).map(|d| {
                    d.as_array()
                        .map(|a| a.iter().map(McpServer::from_json).collect())
                        .unwrap_or_default()
                });
                push(Msg::Servers(list, started));
            }),
        );
    }

    fn load_managed(&self, ctx: &AreaCtx<'_>) {
        let push = self.sink();
        ctx.engine().call(
            EngineCall::get("/api/managed"),
            Box::new(move |res| {
                // app.ts `state.managed?.mcpCatalog ?? []`: a failed read means the community catalog.
                let d = reply_data(res).unwrap_or(Value::Null);
                push(Msg::Managed(Managed {
                    org_name: d
                        .get("orgName")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    // Re-validated here too: the list arrives as JSON over the engine API.
                    catalog: normalize_org_catalog(d.get("mcpCatalog").unwrap_or(&Value::Null)),
                }));
            }),
        );
    }

    fn post(&self, ctx: &AreaCtx<'_>, path: &str, body: &Value) {
        let push = self.sink();
        ctx.engine().call(
            EngineCall::post(path, body.to_string()),
            Box::new(move |_| push(Msg::Changed)),
        );
    }

    /// The list Quick connect shows: an org list replaces the community catalog.
    fn entries(&self) -> &[McpCatalogEntry] {
        if self.managed.catalog.is_empty() {
            &self.community
        } else {
            &self.managed.catalog
        }
    }

    fn drain(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let msgs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        let mut reload = false;
        let mut stale = false;
        for m in msgs {
            stale |= matches!(m, Msg::Servers(..) | Msg::Managed(_));
            match m {
                Msg::Servers(Ok(list), _) => self.servers = Load::Ready(list),
                Msg::Servers(Err(_), Started::No) => self.servers = Load::NotRunning,
                Msg::Servers(Err(why), Started::Yes) => {
                    if !matches!(self.servers, Load::Ready(_)) {
                        self.servers = Load::Failed(why);
                    }
                }
                Msg::Managed(m) => {
                    self.managed = m;
                    self.tok.policy_in = true;
                }
                Msg::Changed => reload = true,
                Msg::QuickSaved {
                    name,
                    vendor_auth,
                    ok,
                } => {
                    self.tok.connecting = None;
                    if !ok {
                        ctx.toast(
                            ToastOpts::new(
                                format!("{name} was not added"),
                                "The engine did not save the server. Try again, or add it by hand under MCP connectors.",
                            )
                            .tone(ToastTone::Danger)
                            .timeout(6000.0),
                        );
                        continue;
                    }
                    self.tok.for_id.clear();
                    reload = true;
                    let mut t = if vendor_auth == McpAuth::Oauth {
                        ToastOpts::new(format!("{name} added"), MCP_OAUTH_HINT).timeout(0.0)
                    } else {
                        ToastOpts::new(
                            format!("{name} connected"),
                            "The agent picks it up on your next turn.",
                        )
                        .timeout(4200.0)
                    };
                    t.meta = Some(META.to_owned());
                    ctx.toast(t);
                }
            }
        }
        if stale {
            self.refresh_facts();
        }
        reload
    }

    /// Draws Quick connect and MCP connectors.
    pub fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_pass_nr();
        if self.seen.replace(pass).is_none_or(|p| pass > p + 1) {
            self.load(ctx);
            self.load_managed(ctx);
        }
        if self.drain(ctx) {
            self.load(ctx);
        }
        if !self.tok.for_id.is_empty() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.tok.for_id.clear();
            self.tok.text.0.clear();
        }
        let mut act = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.quick(ui, ctx, &mut act);
                ui.add_space(18.0);
                self.connectors(ui, ctx, &mut act);
            });
        if let Some(a) = act {
            self.act(ctx, a);
        }
    }

    fn act(&mut self, ctx: &AreaCtx<'_>, a: Action) {
        match a {
            Action::Category(c) => self.category = c,
            Action::Manage => self.jump = true,
            Action::Docs(url) => {
                // `open_external` refuses anything but http(s) with a host.
                let _ = ctx.open_external(&url);
            }
            Action::Connect(id) => self.connect(ctx, &id),
            Action::Toggle(id, on) => {
                self.post(ctx, "/api/mcp/toggle", &json!({ "id": id, "enabled": on }));
            }
            Action::Remove(id) => {
                self.post(ctx, "/api/mcp/remove", &json!({ "id": id }));
                ctx.toast(
                    ToastOpts::new(
                        "Connector removed",
                        "The MCP server was removed; the agent drops it on the next turn.",
                    )
                    .timeout(3000.0),
                );
            }
            Action::Add => self.add(ctx),
            Action::Retry => {
                self.servers = Load::Loading;
                self.load(ctx);
            }
        }
    }

    fn connect(&mut self, ctx: &AreaCtx<'_>, id: &str) {
        // Nothing connects before the organization's list is in, or while a connect runs
        // (the engine adds a server per request, and Enter reaches here past the button).
        if !self.tok.policy_in || self.tok.connecting.is_some() {
            return;
        }
        let Some(e) = self.entries().iter().find(|e| e.id == id).cloned() else {
            return;
        };
        // Never connect an entry that fails the official-domain check.
        if !catalog_entry_is_official(&e) {
            return;
        }
        let mut body = json!({ "name": e.name, "transport": e.transport.as_str(), "url": e.url });
        if e.auth == McpAuth::Token {
            if self.tok.for_id != id {
                id.clone_into(&mut self.tok.for_id);
                self.tok.text.0.clear();
                self.tok.focus = true;
                return;
            }
            let token = self.tok.text.0.trim().to_owned();
            if token.is_empty() {
                ctx.toast(
                    ToastOpts::new(
                        "Paste the token first",
                        format!(
                            "{} needs an access token from {}. The official docs link shows where to create one.",
                            e.name, e.vendor
                        ),
                    )
                    .tone(ToastTone::Warn)
                    .timeout(4200.0),
                );
                return;
            }
            body["token"] = Value::String(token);
            self.tok.text.0.clear();
        }
        self.tok.connecting = Some(e.id.clone());
        let push = self.sink();
        let (name, vendor_auth) = (e.name, e.auth);
        ctx.engine().call(
            EngineCall::post("/api/mcp", body.to_string()),
            Box::new(move |res| {
                let ok = reply_data(res).is_ok_and(|d| !d.is_null());
                push(Msg::QuickSaved {
                    name,
                    vendor_auth,
                    ok,
                });
            }),
        );
    }

    fn add(&mut self, ctx: &AreaCtx<'_>) {
        let name = self.form_name.trim().to_owned();
        let url = self.form_url.trim().to_owned();
        if url.is_empty() {
            ctx.toast(
                ToastOpts::new("URL required", "Enter the MCP server's URL.").timeout(3000.0),
            );
            return;
        }
        let token = self.form_token.0.trim().to_owned();
        let transport = if self.form_sse {
            McpTransport::Sse
        } else {
            McpTransport::Http
        };
        let mut body = json!({
            "name": if name.is_empty() { "MCP server" } else { name.as_str() },
            "url": url,
            "transport": transport.as_str(),
        });
        if !token.is_empty() {
            body["token"] = Value::String(token);
        }
        self.post(ctx, "/api/mcp", &body);
        // app.ts re-renders the card, which empties the form.
        self.form_name.clear();
        self.form_url.clear();
        self.form_token.0.clear();
        self.form_sse = false;
        let mut t = ToastOpts::new(
            "MCP connector added",
            format!(
                "{} is configured - the agent picks it up on your next turn.",
                if name.is_empty() { "Server" } else { &name }
            ),
        )
        .timeout(5000.0);
        t.meta = Some(META.to_owned());
        ctx.toast(t);
    }

    fn quick(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        card_head(ui, ctx, "Quick connect", "official MCP servers");
        let org = !self.managed.catalog.is_empty();
        let src = if org {
            let who = if self.managed.org_name.is_empty() {
                "your organization"
            } else {
                &self.managed.org_name
            };
            format!("Authorized by {who}")
        } else {
            "Community catalog: official vendor endpoints only".to_owned()
        };
        ui.add(egui::Label::new(RichText::new(src).size(12.0).color(col("txt-2"))).truncate());
        ui.add_space(6.0);

        let entries = if org {
            &self.managed.catalog
        } else {
            &self.community
        };
        let mut cats: Vec<McpCategory> = Vec::new();
        for e in entries {
            if !cats.contains(&e.category) {
                cats.push(e.category);
            }
        }
        let cat = self.category.filter(|c| cats.contains(c));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if ui.selectable_label(cat.is_none(), "All").clicked() {
                *act = Some(Action::Category(None));
            }
            for c in &cats {
                if ui.selectable_label(cat == Some(*c), c.label()).clicked() {
                    *act = Some(Action::Category(Some(*c)));
                }
            }
        });
        ui.add_space(8.0);

        let shown: Vec<(&McpCatalogEntry, TileFacts)> = entries
            .iter()
            .zip(self.facts.iter().copied())
            .filter(|(e, _)| cat.is_none_or(|c| e.category == c))
            .collect();
        if shown.is_empty() {
            ui.label(RichText::new("Nothing in this category.").color(col("txt-3")));
        }
        let avail = ui.available_width();
        let cols = ((avail + GAP) / (TILE_MIN_W + GAP)).floor().max(1.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::as_conversions,
            reason = "a small positive column count"
        )]
        let n = cols as usize;
        let tile_w = (avail - GAP * (cols - 1.0)) / cols;
        for row in shown.chunks(n) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for &(e, facts) in row {
                    let tok = &mut self.tok;
                    ui.allocate_ui_with_layout(
                        vec2(tile_w, 0.0),
                        egui::Layout::top_down(Align::Min),
                        |ui| tile(ui, ctx, tok, e, facts, tile_w, act),
                    );
                }
            });
            ui.add_space(GAP);
        }
        let lead = if org {
            "Your organization's policy lists these servers."
        } else {
            "Every entry is the vendor's own endpoint, checked against the vendor's own documentation page; look-alike servers are left out."
        };
        ui.label(
            RichText::new(format!("{lead} Connecting adds the server to MCP connectors below, where you can turn it off or remove it. Tool output is still scanned by the security gate."))
                .size(11.5)
                .color(col("txt-3")),
        );
    }
}

fn tile(
    ui: &mut Ui,
    ctx: &AreaCtx<'_>,
    tok: &mut TokenState,
    e: &McpCatalogEntry,
    facts: TileFacts,
    w: f32,
    act: &mut Option<Action>,
) {
    let p = ctx.palette();
    let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    let TileFacts { official, conn } = facts;
    Frame::new()
        .fill(col("bg-2"))
        .stroke(Stroke::new(1.0, col("line")))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(w - 22.0);
            ui.set_max_width(w - 22.0);
            ui.horizontal(|ui| {
                // Room for the "Added, off" badge.
                let name_w = ui.available_width() - if conn.is_some() { 84.0 } else { 0.0 };
                ui.scope(|ui| {
                    ui.set_max_width(name_w.max(40.0));
                    ui.add(
                        egui::Label::new(RichText::new(&e.name).strong().color(col("txt")))
                            .truncate(),
                    );
                });
                if let Some(on) = conn {
                    badge(
                        ui,
                        if on { "Connected" } else { "Added, off" },
                        col("green-txt"),
                    );
                }
            });
            ui.add(
                egui::Label::new(RichText::new(&e.vendor).size(11.0).color(col("txt-3")))
                    .truncate(),
            );
            ui.horizontal(|ui| {
                badge(ui, e.category.label(), col("accent"));
                badge(ui, e.auth.badge(), col("txt-3"));
            });
            if !official {
                ui.label(
                    RichText::new(NOT_OFFERED_NOTE)
                        .size(11.5)
                        .color(col("amber")),
                );
            } else if let Some(note) = &e.note {
                ui.label(RichText::new(note).size(11.5).color(col("txt-2")));
            }
            ui.horizontal(|ui| {
                if official
                    && named(
                        ui.link("Official docs"),
                        Role::Link,
                        &format!("{} official docs", e.name),
                    )
                    .clicked()
                {
                    *act = Some(Action::Docs(e.docs_url.clone()));
                }
                if !official {
                    named(
                        ui.add_enabled(false, egui::Button::new("Not offered")),
                        Role::Button,
                        &format!("{} not offered", e.name),
                    );
                } else if conn.is_some() {
                    if named(
                        button(ui, "Manage"),
                        Role::Button,
                        &format!("Manage {}", e.name),
                    )
                    .clicked()
                    {
                        *act = Some(Action::Manage);
                    }
                } else {
                    let busy = !tok.policy_in || tok.connecting.is_some();
                    if e.auth == McpAuth::Token && tok.for_id == e.id {
                        ui.spacing_mut().text_edit_width = (ui.available_width() - 80.0).max(60.0);
                        let label = format!("{} token", e.name);
                        let r = secret_field(ui, &mut tok.text.0, &label);
                        if std::mem::take(&mut tok.focus) {
                            r.request_focus();
                        }
                        hint(ui, &r, &tok.text.0, &label, col("txt-4"));
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            *act = Some(Action::Connect(e.id.clone()));
                        }
                    }
                    if named(
                        ui.add_enabled(!busy, egui::Button::new("Connect")),
                        Role::Button,
                        &format!("Connect {}", e.name),
                    )
                    .clicked()
                    {
                        *act = Some(Action::Connect(e.id.clone()));
                    }
                }
            });
        });
}

impl McpScreen {
    fn connectors(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, act: &mut Option<Action>) {
        let p = ctx.palette();
        let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
        let head = card_head(ui, ctx, "MCP connectors", "model context protocol");
        if std::mem::take(&mut self.jump) {
            head.scroll_to_me(Some(Align::TOP));
        }
        match &self.servers {
            Load::Loading => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    one_line_label(ui, "Loading MCP servers");
                });
            }
            Load::NotRunning => {
                one_line_label(ui, "The engine is not running, so MCP servers cannot load.");
                if button(ui, "Retry").clicked() {
                    *act = Some(Action::Retry);
                }
            }
            Load::Failed(why) => {
                ui.label(
                    RichText::new(format!("Couldn't load MCP servers: {why}")).color(col("red")),
                );
                if button(ui, "Retry").clicked() {
                    *act = Some(Action::Retry);
                }
            }
            Load::Ready(list) if list.is_empty() => {
                ui.label(RichText::new(MCP_EMPTY).color(col("txt-3")));
            }
            Load::Ready(list) => {
                for m in list {
                    keyed(ui, ("mcp", &m.name), |ui| server_row(ui, ctx, m, act));
                    ui.add_space(6.0);
                }
            }
        }
        ui.add_space(8.0);
        Frame::new()
            .stroke(Stroke::new(1.0, col("line")))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("+ Add an MCP server")
                        .strong()
                        .color(col("txt")),
                );
                ui.add_space(4.0);
                ui.spacing_mut().text_edit_width =
                    (ui.available_width() - 140.0).clamp(120.0, 420.0);
                ui.horizontal(|ui| {
                    one_line_label(ui, "Name");
                    let r = text_field(ui, &mut self.form_name, "Name");
                    hint(
                        ui,
                        &r,
                        &self.form_name,
                        "e.g. Linear, internal-tools",
                        col("txt-4"),
                    );
                });
                ui.horizontal(|ui| {
                    one_line_label(ui, "Server URL");
                    let r = text_field(ui, &mut self.form_url, "Server URL");
                    hint(
                        ui,
                        &r,
                        &self.form_url,
                        "e.g. https://mcp.example.com/mcp (or /sse)",
                        col("txt-4"),
                    );
                    egui::ComboBox::from_id_salt("mcp-transport")
                        .selected_text(if self.form_sse { "SSE" } else { "HTTP" })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.form_sse, false, "HTTP");
                            ui.selectable_value(&mut self.form_sse, true, "SSE");
                        })
                        .response
                        .widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "Transport")
                        });
                });
                ui.horizontal(|ui| {
                    one_line_label(ui, "Bearer token");
                    let r = secret_field(ui, &mut self.form_token.0, "Bearer token");
                    hint(ui, &r, &self.form_token.0, "Optional", col("txt-4"));
                    if button(ui, "Connect").clicked() {
                        *act = Some(Action::Add);
                    }
                });
            });
        ui.add_space(6.0);
        ui.label(RichText::new(MCP_NOTE).size(11.5).color(col("txt-3")));
    }
}

/// A card's title and sub line; returns the title for scrolling to.
fn card_head(ui: &mut Ui, ctx: &AreaCtx<'_>, title: &str, sub: &str) -> egui::Response {
    let p = ctx.palette();
    let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    let r = ui
        .horizontal(|ui| {
            let r = ui.label(RichText::new(title).size(15.0).strong().color(col("txt")));
            ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(col("txt-3"))).truncate());
            r
        })
        .inner;
    ui.add_space(6.0);
    r
}

/// Gives a repeated control (one per tile or row) an accessible name that says which item.
fn named(resp: egui::Response, role: Role, name: &str) -> egui::Response {
    let enabled = resp.enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(role, enabled, name));
    resp
}

/// Paints placeholder text over an empty field (as `hub_ui`'s fields do).
fn hint(ui: &Ui, r: &egui::Response, value: &str, text: &str, c: Color32) {
    if value.is_empty() {
        ui.painter().text(
            r.rect.left_center() + vec2(lucid_ui_kit::widgets::field_inset(ui), 0.0),
            egui::Align2::LEFT_CENTER,
            text,
            egui::FontId::proportional(12.5),
            c,
        );
    }
}

/// A small pill on one line.
fn badge(ui: &mut Ui, text: &str, c: Color32) {
    Frame::new()
        .fill(c.gamma_multiply(0.14))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(6, 1))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(10.5).color(c)).extend());
        });
}

/// One configured server: name, transport, on/off, masked token, URL, Disable/Enable, Remove.
fn server_row(ui: &mut Ui, ctx: &AreaCtx<'_>, m: &McpServer, act: &mut Option<Action>) {
    let p = ctx.palette();
    let col = |t: &str| p.color(t).unwrap_or(Color32::GRAY);
    Frame::new()
        .fill(col("bg-2"))
        .stroke(Stroke::new(1.0, col("line")))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                badge(ui, &m.transport, col("accent"));
                if m.enabled {
                    badge(ui, "on", col("green-txt"));
                } else {
                    badge(ui, "off", col("txt-3"));
                }
                if m.has_token {
                    badge(
                        ui,
                        &format!("token \u{2022}\u{2022}{}", m.token_last4),
                        col("accent"),
                    );
                }
                ui.add(
                    egui::Label::new(RichText::new(&m.name).strong().color(col("txt"))).truncate(),
                );
            });
            ui.add(
                egui::Label::new(
                    RichText::new(&m.url)
                        .monospace()
                        .size(11.5)
                        .color(col("txt-2")),
                )
                .truncate(),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                let verb = if m.enabled { "Disable" } else { "Enable" };
                if named(
                    button(ui, verb),
                    Role::Button,
                    &format!("{verb} {}", m.name),
                )
                .clicked()
                {
                    *act = Some(Action::Toggle(m.id.clone(), !m.enabled));
                }
                if clicked_once(&named(
                    button(ui, "Remove"),
                    Role::Button,
                    &format!("Remove {}", m.name),
                )) {
                    *act = Some(Action::Remove(m.id.clone()));
                }
            });
        });
}
