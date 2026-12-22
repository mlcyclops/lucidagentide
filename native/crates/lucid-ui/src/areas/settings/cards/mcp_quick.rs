// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `mcpQuick` card, "Quick connect" (`secMcpQuick` in `desktop/renderer/app.ts`, P-SETUX.1,
//! ADR-0616): one-click official MCP servers. An org's managed list (`/api/managed` `mcpCatalog`)
//! replaces the community catalog, never merges with it. The community catalog is a copy of
//! `MCP_COMMUNITY_CATALOG` (`desktop/renderer/mcp_catalog.ts`, owned by the providers area),
//! written by `native/fixtures/lucid-ui/settings/connectors/gen.ts`. Not collapsible.

use egui::{Color32, Key, Label, RichText, Ui, vec2};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label, secret_field};
use serde_json::{Map, Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, s};
use super::mcp::{GAP, Tone, badge, boxed, bump_rev, head, hint, note, rev};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// The community catalog and category labels (`gen.ts` output).
const CATALOG: &str =
    include_str!("../../../../../../fixtures/lucid-ui/settings/connectors/catalog.json");
/// `.mcpq-grid` `minmax(240px, 1fr)`, gap 9 px.
const TILE_MIN: f32 = 240.0;
const TILE_GAP: f32 = 9.0;
const MAX_ORG_ENTRIES: usize = 200;
const MAX_URL: usize = 2048;
const META: &str = "omp owns the connection · tool output is still scanned";

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    let cat: Value = serde_json::from_str(CATALOG).unwrap_or_default();
    Box::new(Quick {
        community: arr(&cat, "entries").iter().map(entry).collect(),
        labels: cat
            .get("labels")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        oauth_hint: s(&cat, "oauthHint").to_owned(),
        managed: Fetch::new("/api/managed"),
        list: Fetch::new("/api/mcp"),
        cat: "all".to_owned(),
        ..Quick::default()
    })
}

/// A `McpCatalogEntry`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    id: String,
    name: String,
    vendor: String,
    category: String,
    url: String,
    transport: String,
    auth: String,
    docs_url: String,
    official_domains: Vec<String>,
    note: String,
}

fn entry(v: &Value) -> Entry {
    Entry {
        id: s(v, "id").to_owned(),
        name: s(v, "name").to_owned(),
        vendor: s(v, "vendor").to_owned(),
        category: s(v, "category").to_owned(),
        url: s(v, "url").to_owned(),
        transport: s(v, "transport").to_owned(),
        auth: s(v, "auth").to_owned(),
        docs_url: s(v, "docsUrl").to_owned(),
        official_domains: arr(v, "officialDomains")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        note: s(v, "note").to_owned(),
    }
}

#[derive(Default)]
struct Quick {
    community: Vec<Entry>,
    labels: Map<String, Value>,
    oauth_hint: String,
    managed: Fetch,
    /// The org list once `/api/managed` answered (empty: none, or the engine failed).
    org: Option<Vec<Entry>>,
    /// The managed list could not be read, so the community list must not be connectable.
    org_unknown: bool,
    org_name: String,
    list: Fetch,
    seen_rev: Option<u64>,
    /// `mcpQuickCat` (memory only, as in the original).
    cat: String,
    /// `mcpQuickTokenFor`: the token tile whose field is open.
    token_for: String,
    token: String,
    focus: bool,
    connect: Call,
    /// The entry whose Connect is in flight.
    connecting: Option<Entry>,
}

enum Act {
    Cat(String),
    Connect(Box<Entry>),
    Docs(String),
    Manage,
}

/// Hand-written so a token typed into a tile never reaches a log.
impl std::fmt::Debug for Quick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Quick")
            .field("org", &self.org.as_ref().map(Vec::len))
            .field("cat", &self.cat)
            .field("token_for", &self.token_for)
            .field(
                "token",
                &if self.token.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field(
                "connecting",
                &self.connecting.as_ref().map(|e| e.id.as_str()),
            )
            .finish_non_exhaustive()
    }
}

impl Card for Quick {
    fn collapsible(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, req: &mut CardReq) {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        let r = rev(ui);
        if self.seen_rev.is_some_and(|x| x != r) {
            self.list.reload(ctx);
        }
        self.seen_rev = Some(r);
        if self.org.is_none() {
            match self.managed.poll(ctx) {
                Load::Ready(v) => {
                    let d = v.get("data").unwrap_or(&Value::Null);
                    self.org = Some(normalize_org(
                        d.get("mcpCatalog").unwrap_or(&Value::Null),
                        &self.labels,
                    ));
                    s(d, "orgName").clone_into(&mut self.org_name);
                }
                Load::Failed(_) => {
                    self.org = Some(Vec::new());
                    self.org_unknown = true;
                }
                Load::Idle | Load::Loading => {}
            }
        }
        self.landed(ui, ctx);
        let act = self.draw(ui, ctx);
        match act {
            Some(Act::Cat(c)) => self.cat = c,
            Some(Act::Connect(e)) => self.start(ctx, *e),
            Some(Act::Docs(url)) => {
                if ctx.open_external(&url).is_err() {
                    ctx.toast(
                        ToastOpts::new("Link not opened", "Only http and https links open.")
                            .tone(ToastTone::Warn),
                    );
                }
            }
            Some(Act::Manage) => req.jump = Some("mcp"),
            None => {}
        }
    }
}

impl Quick {
    fn draw(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> Option<Act> {
        let mut act = None;
        let org = self.org.as_deref().unwrap_or_default();
        let entries = if org.is_empty() {
            self.community.as_slice()
        } else {
            org
        };
        // `setLoaded.has("mcp")`: no "Connected" badges until the list is in.
        let servers = match self.list.poll(ctx) {
            Load::Ready(v) => Some(arr(v, "data")),
            _ => None,
        };
        let src = if org.is_empty() {
            "Community catalog: official vendor endpoints only".to_owned()
        } else {
            let who = if self.org_name.is_empty() {
                "your organization"
            } else {
                &self.org_name
            };
            format!("Authorized by {who}")
        };
        one_line_label(ui, &src);
        if self.org_unknown {
            note(
                ui,
                "Couldn't load your organization's server list, so Connect is off.",
            );
        }
        let mut cats: Vec<&str> = Vec::new();
        for e in entries {
            if !cats.contains(&e.category.as_str()) {
                cats.push(&e.category);
            }
        }
        let cat = if cats.contains(&self.cat.as_str()) {
            self.cat.as_str()
        } else {
            "all"
        };
        ui.horizontal_wrapped(|ui| {
            for c in std::iter::once("all").chain(cats.iter().copied()) {
                let label = if c == "all" {
                    "All"
                } else {
                    label_of(&self.labels, c)
                };
                if ui.selectable_label(c == cat, label).clicked() {
                    act = Some(Act::Cat(c.to_owned()));
                }
            }
        });
        let shown: Vec<&Entry> = entries
            .iter()
            .filter(|e| cat == "all" || e.category == cat)
            .collect();
        if shown.is_empty() {
            ui.label("Nothing in this category.");
        }
        let w = ui.available_width();
        let mut cols: u16 = 1;
        while f32::from(cols + 1) * TILE_MIN + f32::from(cols) * TILE_GAP <= w {
            cols += 1;
        }
        let tiles = TileCtx {
            ctx,
            labels: &self.labels,
            // One connect at a time (a second would replace the first one's result), and none
            // until the organization's list is known.
            idle: self.connecting.is_none() && self.org.is_some() && !self.org_unknown,
        };
        for row in shown.chunks(usize::from(cols)) {
            ui.columns(usize::from(cols), |cs| {
                for (c, e) in cs.iter_mut().zip(row) {
                    let conn = servers
                        .and_then(|list| configured_for(e, list))
                        .map(|m| b(m, "enabled"));
                    let open = e.auth == "token" && self.token_for == e.id;
                    let field = open.then_some((&mut self.token, &mut self.focus));
                    if let Some(a) = tiles.tile(c, e, conn, field) {
                        act = Some(a);
                    }
                }
            });
        }
        note(
            ui,
            &format!(
                "{} Connecting adds the server to MCP connectors below, where you can turn it off or remove it. Tool output is still scanned by the security gate.",
                if org.is_empty() {
                    "Every entry is the vendor's own endpoint, checked against the vendor's own documentation page; look-alike servers are left out."
                } else {
                    "Your organization's policy lists these servers."
                }
            ),
        );
        act
    }

    /// `mcpQuickConnect`.
    fn start(&mut self, ctx: &AreaCtx<'_>, e: Entry) {
        if !is_official(&e) {
            return; // never connect an entry that fails the official-domain check
        }
        let mut body = json!({ "name": e.name, "transport": e.transport, "url": e.url });
        if e.auth == "token" {
            if self.token_for != e.id {
                self.token_for.clone_from(&e.id);
                self.token.clear();
                self.focus = true;
                return;
            }
            let token = self.token.trim();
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
            body["token"] = Value::from(token);
        }
        self.connect
            .send(ctx, EngineCall::post("/api/mcp", body.to_string()));
        self.connecting = Some(e);
    }

    fn landed(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        let Some(r) = self.connect.poll() else {
            return;
        };
        let Some(e) = self.connecting.take() else {
            return;
        };
        let saved = r.is_ok_and(|v| v.get("data").is_some_and(|d| !d.is_null()));
        if !saved {
            ctx.toast(
                ToastOpts::new(
                    format!("{} was not added", e.name),
                    "The engine did not save the server. Try again, or add it by hand under MCP connectors.",
                )
                .tone(ToastTone::Danger)
                .timeout(6000.0),
            );
            return;
        }
        self.token_for.clear();
        self.token.clear();
        bump_rev(ui);
        ui.ctx().request_repaint();
        let mut t = if e.auth == "oauth" {
            // The original adds an "OK" action and no timeout; the kit toast has no actions yet.
            ToastOpts::new(format!("{} added", e.name), self.oauth_hint.as_str())
        } else {
            ToastOpts::new(
                format!("{} connected", e.name),
                "The agent picks it up on your next turn.",
            )
            .timeout(4200.0)
        };
        t.meta = Some(META.to_owned());
        ctx.toast(t);
    }
}

struct TileCtx<'a, 'c> {
    ctx: &'a AreaCtx<'c>,
    labels: &'a Map<String, Value>,
    idle: bool,
}

impl TileCtx<'_, '_> {
    /// `mcpQuickTile`. `conn` is the matching saved server's `enabled`; `field` the open token field.
    fn tile(
        &self,
        ui: &mut Ui,
        e: &Entry,
        conn: Option<bool>,
        field: Option<(&mut String, &mut bool)>,
    ) -> Option<Act> {
        let ctx = self.ctx;
        let official = is_official(e);
        let mut act = None;
        boxed(ui, ctx, "line", |ui| {
            head(
                ui,
                |ui| {
                    if let Some(on) = conn {
                        badge(
                            ui,
                            ctx,
                            if on { "Connected" } else { "Added, off" },
                            Tone::Ok,
                        );
                    }
                },
                |ui| {
                    ui.add(Label::new(RichText::new(&e.name).strong()).truncate());
                },
            );
            ui.add(Label::new(RichText::new(&e.vendor).weak()).truncate());
            ui.horizontal(|ui| {
                badge(ui, ctx, label_of(self.labels, &e.category), Tone::Set);
                let auth = match e.auth.as_str() {
                    "oauth" => "OAuth sign-in",
                    "token" => "Token",
                    _ => "No sign-in",
                };
                badge(ui, ctx, auth, Tone::None);
            });
            if !official {
                let amber = ctx.palette().color("amber").unwrap_or(Color32::YELLOW);
                ui.label(
                    RichText::new("Not offered: its endpoint or docs page is not on a domain the vendor owns.")
                        .color(amber)
                        .size(12.0),
                );
            } else if !e.note.is_empty() {
                note(ui, &e.note);
            }
            ui.horizontal(|ui| {
                if official && ui.link("Official docs").clicked() {
                    act = Some(Act::Docs(e.docs_url.clone()));
                }
                if !official {
                    ui.add_enabled_ui(false, |ui| button(ui, "Not offered"));
                } else if conn.is_some() {
                    if button(ui, "Manage").clicked() {
                        act = Some(Act::Manage);
                    }
                } else {
                    let idle = self.idle;
                    let mut enter = false;
                    if let Some((token, focus)) = field {
                        let name = format!("{} token", e.name);
                        ui.spacing_mut().text_edit_width = (ui.available_width() - 90.0).max(80.0);
                        let r = secret_field(ui, token, &name);
                        hint(ui, &r, token, &name);
                        if *focus {
                            r.request_focus();
                            *focus = false;
                        }
                        enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    }
                    let press = ui
                        .add_enabled_ui(idle, |ui| button(ui, "Connect"))
                        .inner
                        .clicked();
                    if idle && (press || enter) {
                        act = Some(Act::Connect(Box::new(e.clone())));
                    }
                }
            });
        });
        act
    }
}

fn label_of<'a>(labels: &'a Map<String, Value>, cat: &'a str) -> &'a str {
    labels.get(cat).and_then(Value::as_str).unwrap_or(cat)
}

/// Lowercased hostname of an https URL without a trailing dot; `None` for other schemes,
/// credentials in the URL or no host (`httpsHost`).
/// ponytail: IPv6 literals are not parsed: `[::1]` is refused and `[::1]:8443` yields the host `[::1`,
/// where WHATWG gives `[::1]`. No catalog or managed entry uses one; parse brackets if that changes.
fn https_host(raw: &str) -> Option<String> {
    let rest = raw
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("https://"))
        .and_then(|_| raw.get(8..))?;
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    if authority.contains('@') {
        return None;
    }
    let host = match authority.rsplit_once(':') {
        Some((h, port)) if port.chars().all(|c| c.is_ascii_digit()) => h,
        Some(_) => return None,
        None => authority,
    };
    let host = host.to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    (!host.is_empty()).then(|| host.to_owned())
}

/// `host` equals `domain` or is a subdomain of it; a domain needs a dot.
fn host_under(host: &str, domain: &str) -> bool {
    let d = domain.trim().to_lowercase();
    let d = d.trim_matches('.');
    d.contains('.') && (host == d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
}

/// `catalogEntryIsOfficial`: the url host and the docs host each sit under an official domain.
fn is_official(e: &Entry) -> bool {
    let (Some(u), Some(d)) = (https_host(&e.url), https_host(&e.docs_url)) else {
        return false;
    };
    let under = |h: &str| e.official_domains.iter().any(|x| host_under(h, x));
    under(&u) && under(&d)
}

/// `normalizeUrl`: scheme and host lowercased, default port and trailing slashes dropped, query
/// kept, fragment dropped; something that is not a URL is trimmed, lowercased and unslashed.
fn normalize_url(raw: &str) -> String {
    let t = raw.trim();
    let fallback = || t.to_lowercase().trim_end_matches('/').to_owned();
    let Some((scheme, rest)) = t.split_once("://") else {
        return fallback();
    };
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return fallback();
    }
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, h)| h)
        .to_lowercase();
    let default = if scheme == "https" { ":443" } else { ":80" };
    let host = authority.strip_suffix(default).unwrap_or(&authority);
    let host = host.strip_suffix('.').unwrap_or(host);
    let tail = tail.split('#').next().unwrap_or_default();
    let (path, search) = tail.split_once('?').map_or((tail, ""), |(p, q)| (p, q));
    let search = if search.is_empty() {
        String::new()
    } else {
        format!("?{search}")
    };
    format!("{scheme}://{host}{}{search}", path.trim_end_matches('/'))
}

/// `configuredFor`: the saved server whose url matches the entry's.
fn configured_for<'a>(e: &Entry, servers: &'a [Value]) -> Option<&'a Value> {
    let want = normalize_url(&e.url);
    servers.iter().find(|m| {
        m.get("url")
            .and_then(Value::as_str)
            .is_some_and(|u| normalize_url(u) == want)
    })
}

fn capped(v: Option<&Value>, max: usize) -> String {
    v.and_then(Value::as_str)
        .map(|x| x.trim().chars().take(max).collect())
        .unwrap_or_default()
}

fn slug(v: &str) -> String {
    let mut out = String::new();
    for c in v.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').chars().take(64).collect()
}

/// `normalizeOrgCatalog`: re-validates the managed list (untrusted JSON); keeps only well-formed
/// https entries and fills the defaults.
fn normalize_org(raw: &Value, labels: &Map<String, Value>) -> Vec<Entry> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = Vec::new();
    for r in items.iter().take(MAX_ORG_ENTRIES) {
        if !r.is_object() {
            continue;
        }
        let name = capped(r.get("name"), 80);
        let url = s(r, "url").trim().to_owned();
        if name.is_empty() || url.is_empty() || url.chars().count() > MAX_URL {
            continue;
        }
        let Some(host) = https_host(&url) else {
            continue;
        };
        let id = [slug(&capped(r.get("id"), 64)), slug(&name), slug(&host)]
            .into_iter()
            .find(|x| !x.is_empty())
            .unwrap_or_default();
        if id.is_empty() || out.iter().any(|e| e.id == id) {
            continue;
        }
        let docs = s(r, "docsUrl").trim();
        let docs_url = if docs.chars().count() <= MAX_URL && https_host(docs).is_some() {
            docs
        } else {
            ""
        };
        let category = s(r, "category");
        let auth = s(r, "auth");
        let vendor = capped(r.get("vendor"), 120);
        out.push(Entry {
            id,
            vendor: if vendor.is_empty() {
                name.clone()
            } else {
                vendor
            },
            name,
            category: if labels.contains_key(category) {
                category
            } else {
                "saas"
            }
            .to_owned(),
            transport: if s(r, "transport") == "sse" {
                "sse"
            } else {
                "http"
            }
            .to_owned(),
            auth: if ["oauth", "token", "none"].contains(&auth) {
                auth
            } else {
                "oauth"
            }
            .to_owned(),
            url,
            docs_url: docs_url.to_owned(),
            official_domains: vec![host],
            note: capped(r.get("note"), 200),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden() -> Value {
        let g = include_str!("../../../../../../fixtures/lucid-ui/settings/connectors/golden.json");
        serde_json::from_str(g).unwrap_or_default()
    }

    fn labels() -> Map<String, Value> {
        let cat: Value = serde_json::from_str(CATALOG).unwrap_or_default();
        cat.get("labels")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    #[test]
    fn debug_redacts_the_token() {
        let q = Quick {
            token: "tok-secret-9".to_owned(),
            token_for: "acme".to_owned(),
            ..Quick::default()
        };
        let d = format!("{q:?}");
        assert!(!d.contains("tok-secret-9"), "{d}");
        assert!(d.contains("<redacted>") && d.contains("acme"), "{d}");
    }

    #[test]
    fn official_matches_the_spec() {
        let g = golden();
        let cat: Value = serde_json::from_str(CATALOG).unwrap_or_default();
        let entries: Vec<Entry> = arr(&cat, "entries").iter().map(entry).collect();
        assert_eq!(entries.len(), arr(&g, "official").len());
        for (e, want) in entries.iter().zip(arr(&g, "official")) {
            assert_eq!(Some(e.id.as_str()), want[0].as_str());
            assert_eq!(Some(is_official(e)), want[1].as_bool(), "{}", e.id);
        }
    }

    #[test]
    fn configured_for_matches_the_spec() {
        let g = golden();
        let cat: Value = serde_json::from_str(CATALOG).unwrap_or_default();
        let servers = arr(&g, "servers");
        for (e, want) in arr(&cat, "entries")
            .iter()
            .map(entry)
            .zip(arr(&g, "configured"))
        {
            let got = configured_for(&e, servers)
                .and_then(|m| servers.iter().position(|x| std::ptr::eq(x, m)));
            let want = want[1].as_i64().and_then(|i| usize::try_from(i).ok());
            assert_eq!(got, want, "{}", e.id);
        }
    }

    #[test]
    fn org_catalog_matches_the_spec() {
        let g = golden();
        let got = normalize_org(&g["orgRaw"], &labels());
        let want: Vec<(Entry, bool)> = arr(&g, "org")
            .iter()
            .map(|v| (entry(v), b(v, "official")))
            .collect();
        assert_eq!(got.len(), want.len());
        for (e, (w, official)) in got.iter().zip(&want) {
            assert_eq!(e, w);
            assert_eq!(is_official(e), *official, "{}", e.id);
        }
    }
}
