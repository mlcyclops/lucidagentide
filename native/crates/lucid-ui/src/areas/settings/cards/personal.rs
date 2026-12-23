// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `personal` card (`secPersonal`, `secCui`, `passphraseChangeHtml`, `kgHeroBtnHtml` in
//! `desktop/renderer/app.ts`, tiles from `desktop/renderer/personal_stats.ts`): the opt-in toggle,
//! create or unlock with a passphrase, the compartment selector, the KG row, stat tiles, the richer
//! graph toggle, passphrase change, Lock, and the isolated CUI store. Engine routes:
//! `/api/personal*`, `/api/kb/list`, `/api/kb/counts` (`desktop/dev.ts`).
//!
//! Every passphrase is typed into the kit's masked `secret_field_hint` and cleared once sent; the
//! change form keeps its entries until the change works, as the original does.
//! Not here: Windows Hello / Touch ID unlock (`kgDevice*`, main process). The original asks to
//! confirm a compartment switch and a CUI destroy in a toast with buttons; the kit's toast has no
//! actions yet, so the same question is asked inline in the card.

use egui::{CollapsingHeader, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, secret_field_hint, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, s};
use super::workspace::{data, field_row, field_width, post};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, AreaId};

/// A stat tile's inner width.
const TILE_W: f32 = 96.0;

/// `SCOPE_ORDER` with `SCOPE_INFO`: id, label, tone token, note.
const SCOPES: [(&str, &str, &str, &str); 4] = [
    (
        "personal",
        "Personal Life",
        "green",
        "Private to you and encrypted on this device. Used only to tailor responses. New facts are stored here by default.",
    ),
    (
        "work",
        "Work",
        "amber",
        "May include employer-confidential context. Don't store secrets or credentials here; review before exporting or sharing across tools.",
    ),
    (
        "combined",
        "Combined",
        "amber",
        "A union view of Personal + Work + CUI. This crosses boundaries - take care when exporting or sharing. New facts still default to Personal.",
    ),
    (
        "cui",
        "CUI",
        "red",
        "Controlled Unclassified Information handling. Encrypted at rest and NEVER auto-exported or shared with external consumers/harnesses. Follow your organization's CUI policy (e.g. NIST SP 800-171). Do NOT enter classified information.",
    ),
];

fn scope_info(id: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    SCOPES
        .iter()
        .copied()
        .find(|sc| sc.0 == id)
        .unwrap_or(SCOPES[0])
}

/// One stat tile (`StatTile`): caption, display-ready value (`-` is unknown, not zero), note.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tile {
    label: String,
    value: String,
    note: Option<&'static str>,
}

/// `personalStatTiles`: compartments, the CUI tile only when its store exists, then the KGs with
/// the active one first. `kgs` is the `/api/kb/list` data, `pages` the `/api/kb/counts` data.
fn stat_tiles(st: &Value, kgs: &Value, pages: &Value) -> Vec<Tile> {
    let c = st.get("counts").filter(|c| c.is_object());
    let n = |k: &str| {
        c.map_or_else(
            || "-".to_owned(),
            |c| {
                c[k].as_f64()
                    .map_or_else(|| "-".to_owned(), |v| v.to_string())
            },
        )
    };
    let mut t = vec![
        Tile {
            label: "Personal".into(),
            value: n("personal"),
            note: None,
        },
        Tile {
            label: "Work".into(),
            value: n("work"),
            note: None,
        },
    ];
    if b(st, "cuiConfigured") {
        let open = b(st, "cuiUnlocked");
        t.push(Tile {
            label: "CUI".into(),
            value: if open { n("cui") } else { "-".into() },
            note: (!open).then_some("locked"),
        });
    }
    let active = s(kgs, "activeId");
    let list = arr(kgs, "kgs");
    let (first, rest): (Vec<&Value>, Vec<&Value>) = list
        .iter()
        .partition(|k| s(k, "kg_id") == active && !active.is_empty());
    for k in first.into_iter().chain(rest) {
        let id = s(k, "kg_id");
        let is_active = id == active && !active.is_empty();
        let name = s(k, "name").trim();
        t.push(Tile {
            label: if name.is_empty() {
                "Untitled KG".into()
            } else {
                name.to_owned()
            },
            value: pages
                .get("pages")
                .and_then(|p| p.get(id))
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
                .map_or_else(|| "-".to_owned(), |v| v.to_string()),
            note: if is_active {
                Some("active")
            } else {
                b(k, "read_only").then_some("read only")
            },
        });
    }
    t
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Personal::default())
}

/// The action in flight, for its toast.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Act {
    #[default]
    None,
    Enable(bool),
    Ai(bool),
    Setup,
    Unlock,
    Lock,
    Pass(Which),
    Scope,
    CuiSetup,
    CuiUnlock,
    CuiLock,
    Migrate,
    Destroy,
}

/// Which store a passphrase change is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Main,
    Cui,
}

impl Which {
    fn id(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Cui => "cui",
        }
    }
}

/// A question asked inline before acting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Scope(&'static str),
    Destroy,
}

struct Personal {
    status: Fetch,
    kgs: Fetch,
    counts: Fetch,
    pass: String,
    cui_pass: String,
    /// Current, new, confirm; main then CUI.
    change: [[String; 3]; 2],
    call: Call,
    act: Act,
    confirm: Option<Confirm>,
}

/// Never prints the passphrases.
impl std::fmt::Debug for Personal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Personal")
            .field("status", &self.status)
            .field("act", &self.act)
            .field("confirm", &self.confirm)
            .finish_non_exhaustive()
    }
}

impl Default for Personal {
    fn default() -> Self {
        Self {
            status: Fetch::new("/api/personal"),
            kgs: Fetch::new("/api/kb/list"),
            counts: Fetch::new("/api/kb/counts"),
            pass: String::new(),
            cui_pass: String::new(),
            change: Default::default(),
            call: Call::default(),
            act: Act::None,
            confirm: None,
        }
    }
}

/// What a click asked for this frame.
enum Todo {
    Send(Act, &'static str, Value),
    Ask(Confirm),
    Cancel,
    OpenKg,
    Toast(ToastOpts),
}

fn toast(title: &str, desc: &str, ms: f64) -> ToastOpts {
    ToastOpts::new(title, desc).timeout(ms)
}

fn reply_ok(v: &Value) -> (bool, String) {
    let d = data(v);
    let why = match s(d, "error") {
        "" => "Try again.",
        e => e,
    };
    (b(d, "ok"), why.to_owned())
}

impl Personal {
    /// `hydratePersonal`: the status and KG list, then the page counts.
    fn hydrate(&mut self, ctx: &AreaCtx<'_>) {
        self.status.reload(ctx);
        self.kgs.reload(ctx);
        self.counts.reload(ctx);
    }

    fn landed(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        let act = std::mem::take(&mut self.act);
        // A transport failure reads like the original's `post()` returning null: no `ok`, no
        // `error`, so each action shows its own failure title with "Try again.".
        let v = r.unwrap_or(Value::Null);
        let (ok, _) = reply_ok(&v);
        if let Some(t) = act_toast(act, &v) {
            ctx.toast(t);
        }
        // A failed passphrase change keeps the form (`if (r?.ok) hydratePersonal()`).
        match act {
            Act::Pass(_) if !ok => return,
            Act::Pass(which) => self.change[usize::from(which == Which::Cui)] = Default::default(),
            _ => {}
        }
        self.hydrate(ctx);
    }
}

/// The toast an action's reply earns (`app.ts` 20812-20942).
fn act_toast(act: Act, v: &Value) -> Option<ToastOpts> {
    let (ok, why) = reply_ok(v);
    let why = why.as_str();
    match act {
        Act::None | Act::Scope => None,
        Act::CuiSetup | Act::CuiUnlock | Act::CuiLock | Act::Migrate | Act::Destroy => {
            cui_toast(act, v)
        }
        Act::Enable(true) => Some(toast(
            "Personalization on",
            "Set a passphrase to create your encrypted store.",
            2800.0,
        )),
        Act::Enable(false) => Some(toast(
            "Personalization off",
            "Locked and disabled - nothing is learned or recalled.",
            2800.0,
        )),
        Act::Ai(true) => Some(toast(
            "Richer graph on",
            "New turns use the model to extract semantic facts + relationships (one extra call per turn).",
            3200.0,
        )),
        Act::Ai(false) => Some(toast(
            "Richer graph off",
            "Back to offline pattern extraction (no model cost).",
            3200.0,
        )),
        Act::Setup if ok => Some(toast(
            "Store created",
            "Your encrypted personalization store is ready.",
            2600.0,
        )),
        Act::Unlock if ok => Some(toast("Unlocked", "Unlocked for this session.", 2600.0)),
        Act::Setup | Act::Unlock => {
            let title = if act == Act::Setup {
                "Couldn't create store"
            } else {
                "Couldn't unlock"
            };
            let mut t = toast(title, why, 5000.0);
            t.meta = Some("passphrase is never stored or sent anywhere".into());
            Some(t)
        }
        Act::Lock => Some(toast(
            "Locked",
            "Both in-memory keys (main + CUI) were wiped; unlock again to use it.",
            2400.0,
        )),
        Act::Pass(w) if ok => Some(
            toast(
                if w == Which::Cui {
                    "CUI passphrase changed"
                } else {
                    "Passphrase changed"
                },
                "Use the new one from now on; the old one no longer opens the store.",
                4000.0,
            )
            .tone(ToastTone::Ok),
        ),
        Act::Pass(_) => {
            Some(toast("Couldn't change the passphrase", why, 5000.0).tone(ToastTone::Warn))
        }
    }
}

/// The CUI store's toasts.
fn cui_toast(act: Act, v: &Value) -> Option<ToastOpts> {
    let (ok, why) = reply_ok(v);
    let why = why.as_str();
    let d = data(v);
    match act {
        Act::CuiSetup | Act::CuiUnlock => {
            let setup = act == Act::CuiSetup;
            let mut t = match (setup, ok) {
                (true, true) => toast(
                    "CUI store created",
                    "Your isolated, separately-keyed CUI store is ready.",
                    3000.0,
                ),
                (false, true) => toast(
                    "CUI unlocked",
                    "Unlocked until you switch away from CUI.",
                    3000.0,
                ),
                (true, false) => toast("Couldn't create CUI store", why, 5000.0),
                (false, false) => toast("Couldn't unlock CUI", why, 5000.0),
            };
            t.meta = Some(
                if ok {
                    "separate file + passphrase + key from your main store"
                } else {
                    "passphrase is never stored or sent anywhere"
                }
                .into(),
            );
            Some(t)
        }
        Act::CuiLock => Some(toast(
            "CUI locked",
            "Only the CUI key was wiped; your main store stays unlocked.",
            2400.0,
        )),
        Act::Migrate => {
            let moved = d.get("moved").and_then(Value::as_u64).unwrap_or(0);
            let ents = d.get("entities").and_then(Value::as_u64).unwrap_or(0);
            let mut t = if !ok {
                let why = match s(d, "error") {
                    "" => "Unlock both stores first.",
                    e => e,
                };
                toast("Migration not done", why, 5000.0)
            } else if moved > 0 {
                let y = if ents == 1 { "y" } else { "ies" };
                toast(
                    "CUI moved into isolation",
                    &format!(
                        "{moved} fact(s) across {ents} entit{y} relocated into the isolated CUI store and removed from the main store."
                    ),
                    5000.0,
                )
            } else {
                toast(
                    "Nothing to move",
                    "No legacy CUI facts remained in the main store.",
                    5000.0,
                )
            };
            if ok {
                t.meta = Some("audited".into());
            }
            Some(t)
        }
        Act::Destroy => Some(if !ok {
            toast("Not destroyed", why, 5000.0)
        } else if b(d, "destroyed") {
            let facts = d
                .get("facts")
                .and_then(Value::as_u64)
                .map_or_else(String::new, |f| format!(" ({f} fact(s))"));
            toast(
                "CUI records destroyed",
                &format!("The encrypted CUI store was deleted{facts} and its key wiped."),
                5000.0,
            )
        } else {
            toast(
                "Nothing to destroy",
                "There was no CUI store on disk.",
                5000.0,
            )
        }),
        _ => None,
    }
}

impl Card for Personal {
    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.call.poll() {
            self.landed(ctx, r);
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        let busy = self.call.busy();
        // The KG list and counts ride along; a failure leaves dashes, never blocks the card.
        let kgs = match self.kgs.poll(ctx) {
            Load::Ready(v) => data(v).clone(),
            _ => Value::Null,
        };
        let pages = match self.counts.poll(ctx) {
            Load::Ready(v) => data(v).clone(),
            _ => Value::Null,
        };
        let Self {
            status,
            pass,
            cui_pass,
            change,
            confirm,
            ..
        } = self;
        let st = match status.poll(ctx) {
            Load::Idle | Load::Loading => {
                super::super::fetch::ready(ui, &Load::Loading);
                return;
            }
            Load::Failed(why) => {
                unavailable(ui);
                ui.label(RichText::new(why.as_str()).weak());
                return;
            }
            Load::Ready(v) if data(v).is_null() => {
                unavailable(ui);
                return;
            }
            Load::Ready(v) => data(v),
        };
        let p = ctx.palette();
        let fallback = ui.visuals().text_color();
        let tone = |t: &str| p.color(t).unwrap_or(fallback);
        let view = View {
            st,
            kgs: &kgs,
            pages: &pages,
            green: tone("green"),
            amber: tone("amber"),
            red: tone("red"),
            w: field_width(ui, 90.0),
            confirm: *confirm,
        };
        let mut todo: Option<Todo> = None;

        ui.add_enabled_ui(!busy, |ui| {
            body(ui, &view, pass, cui_pass, change, &mut todo);
        });
        self.run(ctx, todo);
    }
}

/// The card under its header: the toggle, then create, unlock or the unlocked store.
fn body(
    ui: &mut Ui,
    view: &View<'_>,
    pass: &mut String,
    cui_pass: &mut String,
    change: &mut [[String; 3]; 2],
    todo: &mut Option<Todo>,
) {
    let st = view.st;
    let mut on = b(st, "enabled");
    if ui
        .checkbox(
            &mut on,
            RichText::new("Learn about me to tailor responses").strong(),
        )
        .changed()
    {
        *todo = Some(Todo::Send(
            Act::Enable(on),
            "/api/personal/enable",
            json!({ "enabled": on }),
        ));
    }
    ui.label(
        "A private knowledge graph of your preferences, decisions, interests & style, \
                 encrypted on this device (AES-256-GCM). Off by default.",
    );
    if !b(st, "enabled") {
        ui.label(
            "Nothing is learned, stored, or recalled until you enable this. Everything \
                     stays local; you can forget or export it anytime.",
        );
        return;
    }
    let w = view.w;
    if !b(st, "configured") {
        ui.label(
            "Set a passphrase to create your encrypted store. It protects your data and \
                     cannot be recovered if lost.",
        );
        let (r, click) = field_row(
            ui,
            "New passphrase",
            w,
            |ui| secret_field_hint(ui, pass, "New passphrase", "New passphrase (min 8 chars)"),
            |ui| button(ui, "Create").clicked(),
        );
        if click || entered(ui, &r) {
            *todo = Some(Todo::Send(
                Act::Setup,
                "/api/personal/setup",
                json!({ "passphrase": std::mem::take(pass) }),
            ));
        }
        return;
    }
    if !b(st, "unlocked") {
        ui.label("Your store is locked. Enter your passphrase to unlock it this session.");
        let (r, click) = field_row(
            ui,
            "Passphrase",
            w,
            |ui| secret_field_hint(ui, pass, "Passphrase", "Passphrase"),
            |ui| button(ui, "Unlock").clicked(),
        );
        if click || entered(ui, &r) {
            *todo = Some(Todo::Send(
                Act::Unlock,
                "/api/personal/unlock",
                json!({ "passphrase": std::mem::take(pass) }),
            ));
        }
        return;
    }

    unlocked(ui, view, cui_pass, change, todo);
}

impl Personal {
    /// Acts on this frame's click.
    fn run(&mut self, ctx: &AreaCtx<'_>, todo: Option<Todo>) {
        match todo {
            None => {}
            Some(Todo::Ask(c)) => self.confirm = Some(c),
            Some(Todo::Cancel) => self.confirm = None,
            Some(Todo::OpenKg) => ctx.open(AreaId::KnowledgeFlat),
            Some(Todo::Toast(t)) => ctx.toast(t),
            Some(Todo::Send(act, path, body)) => {
                self.confirm = None;
                // The original rebuilds the form on a lock, a switch or a destroy, so nothing typed
                // survives to unlock a store later.
                if matches!(act, Act::Lock | Act::CuiLock | Act::Scope | Act::Destroy) {
                    self.pass.clear();
                    self.cui_pass.clear();
                    self.change = Default::default();
                }
                self.act = act;
                self.call.send(ctx, post(path, &body));
            }
        }
    }
}

/// What the unlocked card draws from.
struct View<'a> {
    st: &'a Value,
    kgs: &'a Value,
    pages: &'a Value,
    green: egui::Color32,
    amber: egui::Color32,
    red: egui::Color32,
    /// The card's one field width.
    w: f32,
    confirm: Option<Confirm>,
}

/// The unlocked store: compartments, KGs, tiles, CUI, richer graph, passphrase change, Lock.
fn unlocked(
    ui: &mut Ui,
    v: &View<'_>,
    cui_pass: &mut String,
    change: &mut [[String; 3]; 2],
    todo: &mut Option<Todo>,
) {
    let st = v.st;
    ui.label(RichText::new("Unlocked. New facts pass the security gate before they're remembered; you stay in control.").color(v.green));
    let cur_id = scope_row(ui, v, todo);
    kg_row(ui, v, todo);
    if cur_id == "cui" {
        cui_block(ui, v, cui_pass, &mut change[1], todo);
    }
    legacy_row(ui, v, todo);
    ui.separator();
    let mut ai = b(st, "aiExtract");
    if ui
        .checkbox(
            &mut ai,
            RichText::new("Richer graph (uses the model)").strong(),
        )
        .changed()
    {
        *todo = Some(Todo::Send(
            Act::Ai(ai),
            "/api/personal/ai-extract",
            json!({ "enabled": ai }),
        ));
    }
    ui.label(
        "Extract semantic facts & relationships with the model instead of offline \
         patterns, so related ideas connect across turns. Costs one extra model call per \
         turn. Off by default.",
    );
    change_form(ui, Which::Main, &mut change[0], todo, v.w);
    let r = button(ui, "Lock");
    if tooltip(r, "Lock everything|Wipes BOTH in-memory keys (main + CUI). You'll re-enter your passphrase to use personalization again this session - nothing is learned or recalled while locked.").clicked() {
        *todo = Some(Todo::Send(Act::Lock, "/api/personal/lock", json!({})));
    }
}

/// The compartment selector, its note and the switch question; returns the current scope id.
fn scope_row(ui: &mut Ui, v: &View<'_>, todo: &mut Option<Todo>) -> &'static str {
    let (cur_id, _, cur_tone, cur_note) = scope_info(s(v.st, "scope"));
    let tone = |t: &str| match t {
        "green" => v.green,
        "amber" => v.amber,
        _ => v.red,
    };
    let confirm = &v.confirm;
    tooltip(
        ui.label(RichText::new("Compartment").strong()),
        "Data compartments|Keep Work, Personal, and CUI knowledge separate. CUI lives in its OWN encrypted store with its own passphrase (ADR-0014) and auto-locks when not selected. The active compartment scopes what is learned and recalled; Combined is a union view (never CUI).",
    );
    ui.horizontal_wrapped(|ui| {
        for (id, label, _, note) in SCOPES {
            let r = ui.selectable_label(id == cur_id, label);
            if tooltip(r, &format!("{label}|{note}")).clicked() && id != cur_id {
                *todo = Some(Todo::Ask(Confirm::Scope(id)));
            }
        }
    });
    ui.label(RichText::new(cur_note).color(tone(cur_tone)));
    if let Some(Confirm::Scope(sc)) = *confirm {
        let (_, label, _, note) = scope_info(sc);
        confirm_box(
            ui,
            &format!("Switch to {label}?"),
            note,
            if sc == "cui" {
                "CUI handling applies once you switch."
            } else {
                "This changes what new facts join and what is recalled."
            },
            if sc == "cui" {
                "Switch to CUI"
            } else {
                "Switch"
            },
            todo,
            Todo::Send(Act::Scope, "/api/personal/scope", json!({ "scope": sc })),
        );
    }
    cur_id
}

/// `kgHeroBtnHtml` and the stat tiles.
fn kg_row(ui: &mut Ui, v: &View<'_>, todo: &mut Option<Todo>) {
    let list = arr(v.kgs, "kgs");
    let active = s(v.kgs, "activeId");
    let name = list
        .iter()
        .find(|k| s(k, "kg_id") == active && !active.is_empty())
        .map_or("", |k| s(k, "name").trim());
    let name = if name.is_empty() {
        "My Knowledge"
    } else {
        name
    };
    let em = if list.len() <= 1 {
        "select · edit · upload".to_owned()
    } else {
        format!("{} graphs · select · edit · upload", list.len())
    };
    let hero = ui.add_sized(
        [ui.available_width(), 36.0],
        egui::Button::new(format!("{name}   {em}")),
    );
    if tooltip(hero, "Knowledge graphs · dropdown|Switch the active KG, rename one, seed a new one from a folder, import a .lkgpack you own, or browse Role KG Packs. The active KG is what the agent answers from.").clicked() {
                *todo = Some(Todo::OpenKg);
            }

    // Rows of as many tiles as fit (`.pscope-counts` wraps); a frame's width is unknown to
    // `horizontal_wrapped` before it draws, so the rows are counted here.
    let gap = ui.spacing().item_spacing.x;
    let pitch = TILE_W + 2.0 * 8.0 + gap;
    let room = ui.available_width() + gap;
    let tiles = stat_tiles(v.st, v.kgs, v.pages);
    let per_row = (1..=tiles.len())
        .take_while(|n| f32::from(u16::try_from(*n).unwrap_or(u16::MAX)) * pitch <= room)
        .count()
        .max(1);
    for row in tiles.chunks(per_row) {
        ui.horizontal(|ui| {
            for t in row {
                let tip = match t.note {
                    Some(n) => format!("{} ({n})", t.label),
                    None => t.label.clone(),
                };
                let r = egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.set_width(TILE_W);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&t.value).strong().size(18.0));
                        ui.add(egui::Label::new(&t.label).truncate());
                        if let Some(n) = t.note {
                            ui.label(RichText::new(n).weak().italics());
                        }
                    });
                });
                tooltip(r.response, &tip);
            }
        });
    }
}

/// The legacy CUI facts still in the main store, with the move button.
fn legacy_row(ui: &mut Ui, v: &View<'_>, todo: &mut Option<Todo>) {
    let legacy =
        v.st.get("legacyCuiInMain")
            .and_then(Value::as_u64)
            .unwrap_or(0);
    if legacy == 0 {
        return;
    }
    ui.label(RichText::new(format!("{legacy} legacy CUI fact(s) sit in the main store from before isolation - not recalled or exported.")).color(v.amber));
    if b(v.st, "cuiUnlocked") {
        let r = button(ui, "Move into the CUI store");
        if tooltip(r, "Move into the isolated store|Relocates these cui facts (ids + timestamps preserved) into the separate CUI store, then removes them from the main store. Audited.").clicked() {
            *todo = Some(Todo::Send(Act::Migrate, "/api/personal/cui/migrate", json!({})));
        }
    } else {
        ui.label("Select CUI and unlock its store to move them into isolation.");
    }
}

fn unavailable(ui: &mut Ui) {
    ui.label("Personalization is unavailable - update the GUI server.");
}

/// Enter in a single-line field submits it.
fn entered(ui: &Ui, r: &egui::Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// The inline stand-in for a toast with Cancel and a confirm button.
fn confirm_box(
    ui: &mut Ui,
    title: &str,
    desc: &str,
    meta: &str,
    yes: &str,
    todo: &mut Option<Todo>,
    act: Todo,
) {
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.label(RichText::new(title).strong());
        ui.label(desc);
        ui.label(RichText::new(meta).weak());
        ui.horizontal(|ui| {
            if button(ui, yes).clicked() {
                *todo = Some(act);
            }
            if button(ui, "Cancel").clicked() {
                *todo = Some(Todo::Cancel);
            }
        });
    });
}

/// `passphraseChangeHtml`: collapsed form, both new entries must match.
fn change_form(ui: &mut Ui, which: Which, f: &mut [String; 3], todo: &mut Option<Todo>, w: f32) {
    let what = if which == Which::Cui {
        "CUI passphrase"
    } else {
        "passphrase"
    };
    CollapsingHeader::new(format!("Change {what}"))
        .id_salt(("ppass", which.id()))
        .show(ui, |ui| {
            let hello = if which == Which::Main { " Windows Hello / Touch ID unlock keeps working." } else { "" };
            ui.label(format!("Your store's key stays the same; it is re-sealed under the new {what}, and the old one stops opening the store.{hello}"));
            let [cur, new, conf] = f;
            let name = format!("Current {what}");
            field_row(ui, "Current", w, |ui| secret_field_hint(ui, cur, &name, &name), |_| {});
            let name = format!("New {what}");
            field_row(ui, "New", w, |ui| secret_field_hint(ui, new, &name, &format!("{name} (min 8 chars)")), |_| {});
            let name = format!("Confirm new {what}");
            let (_, click) = field_row(ui, "Confirm", w, |ui| secret_field_hint(ui, conf, &name, &name), |ui| button(ui, "Change").clicked());
            if !click {
                return;
            }
            *todo = Some(if cur.is_empty() || new.is_empty() {
                Todo::Toast(toast("Fill in both passphrases", "Enter the current one and the new one.", 3000.0).tone(ToastTone::Warn))
            } else if new != conf {
                Todo::Toast(toast("The new passphrases don't match", "Type the new passphrase the same way twice.", 3000.0).tone(ToastTone::Warn))
            } else {
                let body = json!({ "which": which.id(), "current": cur.as_str(), "next": new.as_str() });
                Todo::Send(Act::Pass(which), "/api/personal/passphrase", body)
            });
        });
}

/// `secCui`: the isolated CUI store's create, unlock, lock and destroy.
fn cui_block(
    ui: &mut Ui,
    v: &View<'_>,
    pass: &mut String,
    change: &mut [String; 3],
    todo: &mut Option<Todo>,
) {
    let (st, w, red, green, confirm) = (v.st, v.w, v.red, v.green, &v.confirm);
    let configured = b(st, "cuiConfigured");
    if !configured {
        ui.label(RichText::new("The CUI compartment uses a separate encrypted store with its own passphrase (recommended distinct from your main one). Create it to start storing CUI in isolation.").color(red));
        let (r, click) = field_row(
            ui,
            "CUI passphrase",
            w,
            |ui| secret_field_hint(ui, pass, "New CUI passphrase", "New CUI passphrase (min 8)"),
            |ui| button(ui, "Create CUI store").clicked(),
        );
        if click || entered(ui, &r) {
            *todo = Some(Todo::Send(
                Act::CuiSetup,
                "/api/personal/cui/setup",
                json!({ "passphrase": std::mem::take(pass) }),
            ));
        }
        return;
    }
    if b(st, "cuiUnlocked") {
        ui.label(
            RichText::new(
                "CUI store unlocked for this session. It auto-locks when you switch away from CUI.",
            )
            .color(green),
        );
        ui.horizontal(|ui| {
            if tooltip(
                button(ui, "Lock CUI"),
                "Lock the CUI store|Wipes only the CUI key. Your main store stays unlocked.",
            )
            .clicked()
            {
                *todo = Some(Todo::Send(
                    Act::CuiLock,
                    "/api/personal/cui/lock",
                    json!({}),
                ));
            }
            destroy_button(ui, todo);
        });
    } else {
        ui.label(RichText::new("The CUI store is locked (it locks whenever CUI isn't selected). Enter its passphrase to unlock it for this session.").color(red));
        let (r, click) = field_row(
            ui,
            "CUI passphrase",
            w,
            |ui| secret_field_hint(ui, pass, "CUI passphrase", "CUI passphrase"),
            |ui| button(ui, "Unlock CUI").clicked(),
        );
        if click || entered(ui, &r) {
            *todo = Some(Todo::Send(
                Act::CuiUnlock,
                "/api/personal/cui/unlock",
                json!({ "passphrase": std::mem::take(pass) }),
            ));
        }
        destroy_button(ui, todo);
    }
    if *confirm == Some(Confirm::Destroy) {
        confirm_box(
            ui,
            "Destroy CUI records?",
            "This irreversibly DELETES the encrypted CUI store and wipes its key. NARA-aligned records destruction - it cannot be undone. Export a CUI archive first if you need a retained copy.",
            "irreversible · audited",
            "Destroy CUI records",
            todo,
            Todo::Send(Act::Destroy, "/api/personal/cui/destroy", json!({})),
        );
    }
    if b(st, "cuiUnlocked") {
        change_form(ui, Which::Cui, change, todo, w);
    }
}

fn destroy_button(ui: &mut Ui, todo: &mut Option<Todo>) {
    let r = button(ui, "Destroy CUI records");
    if tooltip(r, "Destroy CUI records|Irreversibly deletes the encrypted CUI store file and wipes its key. NARA-aligned records destruction - this cannot be undone.").clicked() {
        *todo = Some(Todo::Ask(Confirm::Destroy));
    }
}

#[cfg(test)]
mod tests {
    use lucid_ui_kit::theme::lucid_dark;
    use serde_json::json;

    use super::{Act, Personal, Todo};
    use crate::areas::{AreaCtx, NoEngine, Requests};

    #[test]
    fn a_switch_or_lock_forgets_typed_passphrases() {
        let requests = Requests::default();
        let ctx = AreaCtx::new(lucid_dark(), &requests, &NoEngine);
        for act in [Act::Scope, Act::Lock, Act::CuiLock, Act::Destroy] {
            let mut p = Personal {
                cui_pass: "cui secret".to_owned(),
                ..Personal::default()
            };
            p.change[1][0] = "old secret".to_owned();
            p.run(
                &ctx,
                Some(Todo::Send(act, "/api/personal/scope", json!({}))),
            );
            assert!(
                p.cui_pass.is_empty() && p.change[1][0].is_empty(),
                "{act:?}"
            );
        }
    }
}
