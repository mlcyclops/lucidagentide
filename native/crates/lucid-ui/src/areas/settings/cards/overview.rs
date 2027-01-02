// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `overview` card, "What's connected" (`secOverview`, `overviewTiles` and `setCountTile` in
//! `desktop/renderer/app.ts`): one tile per thing LUCID is wired to, each read from the route
//! its own card reads, each a button that deep-links to that card. Not collapsible.
//!
//! The original's `getData` turns any failed call into `null`; the tiles keep that: a failed
//! route reads like an empty one (a failed `/api/auth` or `/api/asksage` stays "Checking", as
//! the original's `!a` test does). The tiles redraw every frame, so the original's
//! once-per-frame repaint and its focus restore come for free (tile ids are stable).

use egui::{Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::paint_icon;
use lucid_ui_kit::parts::{Chosen, paint_part};
use lucid_ui_kit::type_scale::{LABEL, ROW, TypeStyle};
use serde_json::Value;

use super::{Card, CardReq, policy_notes};
use crate::areas::AreaCtx;
use crate::areas::settings::fetch::{Fetch, Load, arr, b, s};

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Overview::default())
}

/// The routes the tiles read (`hydrateSettings`), each the one its own card reads.
#[derive(Debug)]
struct Overview {
    managed: Fetch,
    workspace: Fetch,
    auth: Fetch,
    asksage: Fetch,
    local: Fetch,
    mcp: Fetch,
    agents: Fetch,
    voice: Fetch,
    embeddings: Fetch,
}

impl Default for Overview {
    fn default() -> Self {
        Self {
            managed: Fetch::new("/api/managed"),
            workspace: Fetch::new("/api/workspace"),
            auth: Fetch::new("/api/auth"),
            asksage: Fetch::new("/api/asksage"),
            local: Fetch::new("/api/local-providers"),
            mcp: Fetch::new("/api/mcp"),
            agents: Fetch::new("/api/agents"),
            voice: Fetch::new("/api/voice-settings"),
            embeddings: Fetch::new("/api/embeddings-config"),
        }
    }
}

/// `SetTileTone`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Off,
    Warn,
    Wait,
    Info,
}

/// `SetTile`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tile {
    sec: &'static str,
    title: &'static str,
    tone: Tone,
    badge: String,
    detail: String,
}

impl Tile {
    /// Its `icons.ts` glyph.
    fn icon(&self) -> &'static str {
        match self.sec {
            "workspace" => "folder",
            "providers" => "spark",
            "localProviders" => "gauge",
            "mcp" => "plugins",
            "agents" => "link",
            "voice" => "volume",
            "embeddings" => "search",
            _ => "shield",
        }
    }
}

/// What a route gave the tiles.
#[derive(Debug, Clone, Copy)]
enum Got<'a> {
    /// In flight.
    Pending,
    /// The original's `null`: a failed call or `data: null`.
    Null,
    /// The envelope's `data`.
    Data(&'a Value),
}

impl<'a> Got<'a> {
    fn data(self) -> Option<&'a Value> {
        match self {
            Got::Data(v) => Some(v),
            Got::Pending | Got::Null => None,
        }
    }

    /// A list read: `None` while pending, empty for `null`.
    fn list(self, pick: impl Fn(&'a Value) -> &'a [Value]) -> Option<&'a [Value]> {
        match self {
            Got::Pending => None,
            Got::Null => Some(&[]),
            Got::Data(v) => Some(pick(v)),
        }
    }
}

fn landed(l: &Load) -> Got<'_> {
    match l {
        Load::Idle | Load::Loading => Got::Pending,
        Load::Failed(_) => Got::Null,
        Load::Ready(v) => v
            .get("data")
            .filter(|d| !d.is_null())
            .map_or(Got::Null, Got::Data),
    }
}

fn tile(sec: &'static str, title: &'static str, tone: Tone, badge: &str, detail: &str) -> Tile {
    Tile {
        sec,
        title,
        tone,
        badge: badge.to_owned(),
        detail: detail.to_owned(),
    }
}

/// `SET_WAIT`.
fn wait(sec: &'static str, title: &'static str) -> Tile {
    tile(
        sec,
        title,
        Tone::Wait,
        "Checking",
        "Reading the current state",
    )
}

fn names<'a>(items: impl Iterator<Item = &'a Value>) -> String {
    items.map(|x| s(x, "name")).collect::<Vec<_>>().join(", ")
}

/// `setCountTile`.
fn count_tile(sec: &'static str, title: &'static str, items: Option<&[Value]>, none: &str) -> Tile {
    let Some(items) = items else {
        return wait(sec, title);
    };
    if items.is_empty() {
        return tile(sec, title, Tone::Off, "None", none);
    }
    let on: Vec<&Value> = items.iter().filter(|x| b(x, "enabled")).collect();
    let detail = if on.is_empty() {
        names(items.iter())
    } else {
        names(on.iter().copied())
    };
    let tone = if on.is_empty() { Tone::Warn } else { Tone::Ok };
    tile(
        sec,
        title,
        tone,
        &format!("{}/{} on", on.len(), items.len()),
        &detail,
    )
}

fn as_list(d: &Value) -> &[Value] {
    d.as_array().map_or(&[], Vec::as_slice)
}

/// `HUB_NON_MODEL_EXCLUDE` (`desktop/renderer/provider_hub.ts`).
const NON_MODEL: [&str; 2] = ["elevenlabs", "typesafe"];

/// `providerConfigured`.
fn configured(p: &Value) -> bool {
    b(p, "oauthActive") || b(p, "keySet") || arr(p, "fields").iter().any(|f| b(f, "set"))
}

fn tts_label(id: &str) -> &str {
    match id {
        "elevenlabs" => "ElevenLabs",
        "openai-tts" => "OpenAI",
        "local-tts" => "on-device",
        "dots-tts" => "dots.tts",
        other => other,
    }
}

fn stt_label(id: &str) -> &str {
    match id {
        "elevenlabs" => "ElevenLabs",
        "whisper" => "Whisper",
        "whistle" => "Whistle",
        other => other,
    }
}

/// `CUSTODY_LABEL`; an unknown custody reads `undefined` in the original.
fn custody_label(id: &str) -> &str {
    match id {
        "dpapi" => "Windows DPAPI",
        "keychain" => "macOS Keychain",
        "libsecret" => "Secret Service",
        "plaintext-file" => "a plain file",
        _ => "undefined",
    }
}

fn workspace_tile(ws: Got<'_>) -> Tile {
    match ws {
        Got::Data(w) => tile("workspace", "Workspace", Tone::Ok, "Open", s(w, "current")),
        Got::Null => tile(
            "workspace",
            "Workspace",
            Tone::Off,
            "No folder",
            "Pick a folder to work in",
        ),
        Got::Pending => wait("workspace", "Workspace"),
    }
}

fn providers_tile(auth: Option<&Value>) -> Tile {
    let Some(a) = auth else {
        return wait("providers", "Providers");
    };
    let on: Vec<&Value> = ["gateway", "majors", "others"]
        .iter()
        .flat_map(|k| arr(a, k))
        .filter(|p| !NON_MODEL.contains(&s(p, "id")) && configured(p))
        .collect();
    if on.is_empty() {
        return tile(
            "providers",
            "Providers",
            Tone::Off,
            "Not connected",
            "Sign in or paste a key to start chatting",
        );
    }
    tile(
        "providers",
        "Providers",
        Tone::Ok,
        &format!("{} connected", on.len()),
        &names(on.into_iter()),
    )
}

fn asksage_tile(ask: Option<&Value>) -> Tile {
    match ask {
        None => wait("asksage", "AskSage gateway"),
        Some(a) if b(a, "configured") => tile(
            "asksage",
            "AskSage gateway",
            Tone::Ok,
            "Connected",
            if b(a, "only") {
                "Lockdown on: every turn routes through the gateway"
            } else {
                "Configured, lockdown off"
            },
        ),
        Some(_) => tile(
            "asksage",
            "AskSage gateway",
            Tone::Off,
            "Not set up",
            "For Government and CUI work",
        ),
    }
}

fn local_tile(local: Option<&[Value]>) -> Tile {
    match local {
        None => wait("localProviders", "Local providers"),
        Some([]) => tile(
            "localProviders",
            "Local providers",
            Tone::Off,
            "None",
            "Ollama, vLLM or another self-hosted endpoint",
        ),
        Some(l) => tile(
            "localProviders",
            "Local providers",
            Tone::Ok,
            &format!("{} added", l.len()),
            &names(l.iter()),
        ),
    }
}

fn voice_tile(voice: Option<&Value>) -> Tile {
    let Some(v) = voice else {
        return wait("voice", "Voice");
    };
    let badge = if b(v, "ttsAutoSpeak") {
        "Auto-speak on"
    } else {
        "Selected"
    };
    let detail = format!(
        "Read aloud: {}, dictation: {}",
        tts_label(s(v, "ttsProvider")),
        stt_label(s(v, "sttProvider"))
    );
    tile("voice", "Voice", Tone::Info, badge, &detail)
}

fn vault_tile(auth: Option<&Value>) -> Tile {
    const T: &str = "Credential vault";
    let Some(a) = auth else {
        return wait("vault", T);
    };
    let Some(v) = a.get("vault").filter(|v| v.is_object()) else {
        return tile(
            "vault",
            T,
            Tone::Info,
            "Not reported",
            "The engine did not report its key store",
        );
    };
    let custody = s(v, "custody");
    if s(v, "state") != "ok" {
        let detail = match s(v, "detail") {
            "" => format!("The {} store could not be read", custody_label(custody)),
            d => d.to_owned(),
        };
        return tile("vault", T, Tone::Warn, "Unavailable", &detail);
    }
    if custody == "plaintext-file" {
        return tile(
            "vault",
            T,
            Tone::Warn,
            "Plain file",
            "Keys are kept in a plain file on this machine",
        );
    }
    let detail = format!("Keys encrypted by {}", custody_label(custody));
    tile("vault", T, Tone::Ok, "Protected", &detail)
}

/// A failed read is `{ cfg: null, active: false }` in the original: "Off".
fn embeddings_tile(emb: Got<'_>) -> Tile {
    const T: &str = "Semantic search";
    let e = match emb {
        Got::Pending => return wait("embeddings", T),
        Got::Null => None,
        Got::Data(e) => Some(e),
    };
    let cfg = e.and_then(|e| e.get("config")).filter(|c| c.is_object());
    if e.is_some_and(|e| b(e, "active")) {
        let model = cfg.map_or("", |c| s(c, "model"));
        let detail = if model.is_empty() {
            "Embedding endpoint active"
        } else {
            model
        };
        tile("embeddings", T, Tone::Ok, "On", detail)
    } else if cfg.is_some_and(|c| b(c, "enabled")) {
        tile(
            "embeddings",
            T,
            Tone::Warn,
            "Needs attention",
            "Saved, but needs a key or a relaunch",
        )
    } else {
        tile("embeddings", T, Tone::Off, "Off", "Lexical search only")
    }
}

impl Overview {
    /// `overviewTiles`.
    fn tiles(&mut self, ctx: &AreaCtx<'_>) -> Vec<Tile> {
        let auth = landed(self.auth.poll(ctx)).data();
        // `hydrateLocalProviders` catches a failure to `[]` and still marks the card loaded.
        let local = landed(self.local.poll(ctx)).list(|d| arr(d, "providers"));
        vec![
            workspace_tile(landed(self.workspace.poll(ctx))),
            providers_tile(auth),
            asksage_tile(landed(self.asksage.poll(ctx)).data()),
            local_tile(local),
            count_tile(
                "mcp",
                "MCP servers",
                landed(self.mcp.poll(ctx)).list(as_list),
                "Quick connect lists official servers",
            ),
            count_tile(
                "agents",
                "Remote agents",
                landed(self.agents.poll(ctx)).list(as_list),
                "Hermes or OpenClaw through the agent firewall",
            ),
            voice_tile(landed(self.voice.poll(ctx)).data()),
            vault_tile(auth),
            embeddings_tile(landed(self.embeddings.poll(ctx))),
        ]
    }
}

/// `.set-tiles`: `repeat(auto-fill, minmax(240px, 1fr))`, gap from `--set-gap-card`.
const TILE_MIN_W: f32 = 240.0;
const GAP: f32 = 12.0;
/// The space between a tile's two lines (`.set-tile { gap: 6px }`).
const LINE_GAP: f32 = 6.0;
/// `.set-tile-t`.
const TITLE: TypeStyle = ROW.weight(650.0).in_control();
/// `.set-tile-d`.
const DETAIL: TypeStyle = LABEL.in_control();

/// One `.set-tile` button; returns whether it was clicked.
fn draw_tile(ui: &mut Ui, t: &Tile, width: f32) -> bool {
    const ICON: f32 = 15.0;
    let l = look(ui.ctx());
    let part = &l.tile;
    let m = part.margin();
    let tag = match t.tone {
        Tone::Ok => &l.tile_badge_ok,
        Tone::Warn => &l.tile_badge_warn,
        Tone::Info => &l.tile_badge_info,
        Tone::Wait => &l.tile_badge_wait,
        Tone::Off => &l.tile_badge,
    };
    let head = TITLE.line_px().max(tag.height());
    let size = vec2(width, head + LINE_GAP + DETAIL.line_px() + m.sum().y);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let name = format!("{}: {}. Open its settings", t.title, t.badge);
    let enabled = resp.enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, &name));
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    let ctx = ui.ctx();
    let painter = paint_part(ui, rect, &resp, part, Chosen::No).painter;
    let inner = rect - m;
    let mid = inner.top() + head / 2.0;
    let pad = tag.margin().sum();
    let ink = tag.rest.text;
    let badge = tag.text.one_line(ctx, &t.badge, ink, inner.width() * 0.6);
    let size = vec2(badge.size().x + pad.x, tag.height());
    let at = Rect::from_min_size(pos2(inner.right() - size.x, mid - size.y / 2.0), size);
    tag.rest.paint(&painter, at);
    painter.galley(at.center() - badge.size() / 2.0, badge, ink);
    let icon = Rect::from_center_size(
        pos2(inner.left() + ICON / 2.0, mid),
        egui::Vec2::splat(ICON),
    );
    paint_icon(&painter, icon, t.icon(), l.accent_2);
    let left = icon.right() + 8.0;
    let title = TITLE.one_line(ctx, t.title, l.txt, at.left() - 8.0 - left);
    painter.galley(pos2(left, mid - title.size().y / 2.0), title, l.txt);
    let detail = DETAIL.one_line(ctx, &t.detail, l.txt_3, inner.width());
    let below = pos2(inner.left(), inner.bottom() - detail.size().y);
    painter.galley(below, detail, l.txt_3);
    resp.clicked()
}

impl Card for Overview {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, req: &mut CardReq) {
        let tiles = self.tiles(ctx);
        policy_notes(ui, ctx, self.managed.poll(ctx));
        let avail = ui.available_width();
        // Column count rounds toward zero: f32 to usize has no lossless cast, so count up.
        let mut cols = 1_usize;
        let mut need = TILE_MIN_W * 2.0 + GAP;
        while need <= avail {
            cols += 1;
            need += TILE_MIN_W + GAP;
        }
        let gaps: f32 = (1..cols).map(|_| GAP).sum();
        let per = cols_f32(cols);
        let w = ((avail - gaps) / per).max(0.0);
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        for row in tiles.chunks(cols) {
            ui.horizontal(|ui| {
                for t in row {
                    if draw_tile(ui, t, w) {
                        req.jump = Some(t.sec);
                    }
                }
            });
        }
    }

    fn collapsible(&self) -> bool {
        false
    }
}

/// `n` as f32 for small counts (the tile grid has at most nine columns).
fn cols_f32(n: usize) -> f32 {
    (0..n).map(|_| 1.0).sum()
}
