// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `personal` card (`secPersonal`, `secCui`, `passphraseChangeHtml`, `kgHeroBtnHtml` in
//! `desktop/renderer/app.ts`, tiles from `desktop/renderer/personal_stats.ts`): the opt-in toggle,
//! create or unlock with a passphrase, the compartment selector, the KG row, stat tiles, the richer
//! graph toggle, passphrase change, Lock, and the isolated CUI store. Engine routes:
//! `/api/personal*`, `/api/kb/list`, `/api/kb/counts` (`desktop/dev.ts`).
//!
//! Every passphrase is typed into the kit's masked field and cleared once sent; the
//! change form keeps its entries until the change works, as the original does.
//! Not here: Windows Hello / Touch ID unlock (`kgDevice*`, main process). The original asks to
//! confirm a compartment switch and a CUI destroy in a toast with buttons; the kit's toast has no
//! actions yet, so the same question is asked inline in the card.

use egui::{Rect, Response, Role, ScrollArea, Sense, Stroke, Ui, Vec2, WidgetInfo, pos2, vec2};
use lucid_ui_kit::look::{Look, look};
use lucid_ui_kit::paint::{mix, paint_icon};
use lucid_ui_kit::parts::form::{Chip, Span, group_label, info_dot, note_rich, note_with, toggle};
use lucid_ui_kit::parts::{Button, ButtonKind, NoteTone, TextInput, surface};
use lucid_ui_kit::type_scale::{CAPTION, PANEL_TITLE, TypeStyle};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, tooltip};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, Load, arr, b, not_done, refusal, s};
use super::super::form::{
    bare_row, field_width, icon_btn, lead, note, note_icon, rule, trail_width,
};
use super::workspace::{data, post};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, AreaId};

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
    /// Whose number it is.
    of: Of,
}

/// What a tile counts; it colors the figure (`.psc-personal` and so on).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Personal,
    Work,
    Cui,
    Kg,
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
            of: Of::Personal,
        },
        Tile {
            label: "Work".into(),
            value: n("work"),
            note: None,
            of: Of::Work,
        },
    ];
    if b(st, "cuiConfigured") {
        let open = b(st, "cuiUnlocked");
        t.push(Tile {
            label: "CUI".into(),
            value: if open { n("cui") } else { "-".into() },
            note: (!open).then_some("locked"),
            of: Of::Cui,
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
            of: Of::Kg,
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
        // These carry no `ok` of their own in `data`: the reply's says whether they were done.
        if matches!(
            act,
            Act::Enable(_) | Act::Ai(_) | Act::Lock | Act::CuiLock | Act::Scope
        ) && let Some(why) = refusal(&r)
        {
            not_done(ctx, "Personalization not changed", why);
            self.hydrate(ctx);
            return;
        }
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
    /// Reads the status while the card is still closed, for [`Card::starts_open`].
    fn shown(&mut self, _ui: &Ui, ctx: &AreaCtx<'_>) -> bool {
        self.status.poll(ctx);
        true
    }

    /// `maybeOnboardPersonal`: open until a passphrase is set, so the way to set one is not hidden.
    fn starts_open(&self) -> Option<bool> {
        match self.status.state() {
            Load::Ready(v) if data(v).is_object() => Some(!b(data(v), "configured")),
            Load::Ready(_) | Load::Failed(_) => Some(false),
            Load::Idle | Load::Loading => None,
        }
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.call.poll() {
            self.landed(ctx, r);
        }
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
                note_rich(ui, NoteTone::Warn, "info", &[Span::T(why)]);
                return;
            }
            Load::Ready(v) if data(v).is_null() => {
                unavailable(ui);
                return;
            }
            Load::Ready(v) => data(v),
        };
        let view = View {
            st,
            kgs: &kgs,
            pages: &pages,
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
    let about = [Span::T(
        "a private knowledge graph of your preferences, decisions, interests & style, \
         encrypted on this device (AES-256-GCM). Off by default.",
    )];
    lead(ui);
    if toggle(ui, &mut on, "Learn about me to tailor responses", &about).changed() {
        *todo = Some(Todo::Send(
            Act::Enable(on),
            "/api/personal/enable",
            json!({ "enabled": on }),
        ));
    }
    if !b(st, "enabled") {
        note_icon(
            ui,
            "shield",
            "Nothing is learned, stored, or recalled until you enable this. Everything stays local; you can forget or export it anytime.",
        );
        return;
    }
    if !b(st, "configured") {
        note(
            ui,
            "Set a passphrase to create your encrypted store. It protects your data and **cannot be recovered** if lost.",
        );
        let hint = "New passphrase (min 8 chars)";
        let (r, click) = pass_row(ui, pass, ("New passphrase", hint), "Create", ButtonKind::Ok);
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
        note(
            ui,
            "Your store is locked. Enter your passphrase to unlock it this session.",
        );
        let name = "Passphrase";
        let (r, click) = pass_row(ui, pass, (name, name), "Unlock", ButtonKind::Ok);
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

/// `.prov-row`: a masked field and the button that sends it.
fn pass_row(
    ui: &mut Ui,
    value: &mut String,
    (name, hint): (&str, &str),
    label: &str,
    kind: ButtonKind,
) -> (Response, bool) {
    let w = field_width(ui, trail_width(ui, &[&[("shield", label)]]));
    let field = TextInput::new(value, name).hint(hint).secret().width(w);
    bare_row(
        ui,
        w,
        |ui| ui.add(field),
        |ui| icon_btn(ui, "shield", label, kind).clicked(),
    )
}

/// What the unlocked card draws from.
struct View<'a> {
    st: &'a Value,
    kgs: &'a Value,
    pages: &'a Value,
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
    let text = "Unlocked. New facts pass the security gate before they're remembered; you stay in control.";
    note_rich(ui, NoteTone::Ok, "check", &[Span::T(text)]);
    let cur_id = scope_row(ui, v, todo);
    kg_row(ui, v, todo);
    if cur_id == "cui" {
        cui_block(ui, v, cui_pass, &mut change[1], todo);
    }
    legacy_row(ui, v, todo);
    rule(ui);
    let mut ai = b(st, "aiExtract");
    let about = [Span::T(
        "extract semantic facts & relationships with the model instead of offline patterns, so \
         related ideas connect across turns. Costs one extra model call per turn. Off by default.",
    )];
    if toggle(ui, &mut ai, "Richer graph (uses the model)", &about).changed() {
        *todo = Some(Todo::Send(
            Act::Ai(ai),
            "/api/personal/ai-extract",
            json!({ "enabled": ai }),
        ));
    }
    change_form(ui, Which::Main, &mut change[0], todo);
    let r = icon_btn(ui, "shield", "Lock", ButtonKind::Default);
    if tooltip(r, "Lock everything|Wipes BOTH in-memory keys (main + CUI). You'll re-enter your passphrase to use personalization again this session - nothing is learned or recalled while locked.").clicked() {
        *todo = Some(Todo::Send(Act::Lock, "/api/personal/lock", json!({})));
    }
}

/// The compartment selector, its note and the switch question; returns the current scope id.
fn scope_row(ui: &mut Ui, v: &View<'_>, todo: &mut Option<Todo>) -> &'static str {
    let (cur_id, _, tone, cur_note) = scope_info(s(v.st, "scope"));
    let confirm = &v.confirm;
    let l = look(ui.ctx());
    let line = vec2(ui.available_width(), 18.0);
    ui.allocate_ui_with_layout(line, egui::Layout::right_to_left(egui::Align::Center), |ui| {
        info_dot(ui, "Data compartments|Keep Work, Personal, and CUI knowledge separate. CUI lives in its OWN encrypted store with its own passphrase (ADR-0014) and auto-locks when not selected. The active compartment scopes what is learned and recalled; Combined is a union view (never CUI).");
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            group_label(ui, "Compartment");
        });
    });
    surface(ui, &l.scope, &l.scope.rest, |ui| {
        const GAP: f32 = 4.0;
        let w = (ui.available_width() - 3.0 * GAP) / 4.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (id, label, _, note) in SCOPES {
                let item = Chip::new(&l.scope_item, label).width(w);
                let r = ui.add(item.selected(id == cur_id));
                if tooltip(r, &format!("{label}|{note}")).clicked() && id != cur_id {
                    *todo = Some(Todo::Ask(Confirm::Scope(id)));
                }
            }
            lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), GAP);
        });
    });
    let (part, icon, ink) = match tone {
        "green" => (&l.scope_note_ok, "info", l.green),
        "amber" => (&l.scope_note_warn, "info", l.amber),
        _ => (&l.scope_note_danger, "shield", l.red),
    };
    let out = surface(ui, part, &part.rest, |ui| {
        ui.set_width(ui.available_width());
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 21,
                ..egui::Margin::ZERO
            })
            .show(ui, |ui| part.text.label(ui, cur_note, part.rest.text));
    });
    let at = out.response.rect.min + vec2(12.0, 11.0);
    let at = Rect::from_min_size(at, Vec2::splat(13.0));
    paint_icon(ui.painter(), at, icon, ink);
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
    let hero = Chip::new(&look(ui.ctx()).kg_hero, name)
        .icon("graph", 14.0)
        .rest(&em)
        .width(ui.available_width());
    let hero = ui.add(hero);
    if tooltip(hero, "Knowledge graphs · dropdown|Switch the active KG, rename one, seed a new one from a folder, import a .lkgpack you own, or browse Role KG Packs. The active KG is what the agent answers from.").clicked() {
                *todo = Some(Todo::OpenKg);
            }

    stat_grid(ui, &stat_tiles(v.st, v.kgs, v.pages));
}

/// `.pscope-counts`: tiles at least 84px wide that share the row, two rows high, then it scrolls.
fn stat_grid(ui: &mut Ui, tiles: &[Tile]) {
    const GAP: f32 = 5.0;
    const TILE: Vec2 = vec2(84.0, 49.0);
    let l = look(ui.ctx());
    let room = ui.available_width() + GAP;
    let per_row = (1..=tiles.len())
        .take_while(|n| f32::from(u16::try_from(*n).unwrap_or(u16::MAX)) * (TILE.x + GAP) <= room)
        .count()
        .max(1);
    let n = f32::from(u16::try_from(per_row).unwrap_or(u16::MAX));
    let width = room / n - GAP;
    ScrollArea::vertical()
        .id_salt("pscope-counts")
        .max_height(2.0 * TILE.y + GAP)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(GAP, GAP);
            for row in tiles.chunks(per_row) {
                ui.horizontal(|ui| {
                    for t in row {
                        stat(ui, l, t, vec2(width, TILE.y));
                    }
                });
            }
        });
}

/// `.psc`: the figure, its one-line label and the note under it.
fn stat(ui: &mut Ui, l: &Look, t: &Tile, size: Vec2) {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    l.stat.rest.paint(ui.painter(), rect);
    let ink = match t.of {
        Of::Personal => l.green,
        Of::Work => l.amber,
        Of::Cui => l.red,
        Of::Kg => l.accent_2,
    };
    let lines = [
        (
            Some(t.value.as_str()),
            PANEL_TITLE.weight(700.0).line(1.25).mono(),
            ink,
        ),
        (
            Some(t.label.as_str()),
            TypeStyle::new(9.0).line(1.3).spacing(0.45).upper(),
            l.txt_4,
        ),
        (
            t.note,
            TypeStyle::new(8.5).line(1.2).spacing(0.34),
            l.txt_4.gamma_multiply(0.72),
        ),
    ];
    let all: f32 = lines
        .iter()
        .filter(|(text, ..)| text.is_some())
        .map(|(_, style, _)| style.line_px())
        .sum();
    let mut top = rect.center().y - all / 2.0;
    for (i, (text, style, ink)) in lines.into_iter().enumerate() {
        let Some(text) = text else { continue };
        let g = style.one_line(ui.ctx(), text, ink, size.x - 14.0);
        let at =
            Rect::from_center_size(pos2(rect.center().x, top + style.line_px() / 2.0), g.size());
        top += style.line_px();
        let node = ui.interact(at, resp.id.with(i), Sense::hover());
        node.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
        ui.painter().galley(at.min, g, ink);
    }
    let tip = match t.note {
        Some(n) => format!("{} ({n})", t.label),
        None => t.label.clone(),
    };
    tooltip(resp, &tip);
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
    let open = b(v.st, "cuiUnlocked");
    let mut text = format!(
        "{legacy} legacy CUI fact(s) sit in the main store from before isolation - not recalled or exported."
    );
    if !open {
        text.push_str(" Select CUI and unlock its store to move them into isolation.");
    }
    note_with(ui, NoteTone::Warn, "info", &[Span::T(&text)], |ui| {
        if !open {
            return;
        }
        let r = icon_btn(ui, "shield", "Move into the CUI store", ButtonKind::Default);
        if tooltip(r, "Move into the isolated store|Relocates these cui facts (ids + timestamps preserved) into the separate CUI store, then removes them from the main store. Audited.").clicked() {
            *todo = Some(Todo::Send(Act::Migrate, "/api/personal/cui/migrate", json!({})));
        }
    });
}

fn unavailable(ui: &mut Ui) {
    note(
        ui,
        "Personalization is unavailable - update the GUI server.",
    );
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
    let spans = [Span::B(title), Span::T(" "), Span::T(desc)];
    note_with(ui, NoteTone::Warn, "info", &spans, |ui| {
        let quiet = look(ui.ctx()).txt_3;
        CAPTION.label(ui, meta, quiet);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if ui.add(Button::new(yes).kind(ButtonKind::Danger)).clicked() {
                *todo = Some(act);
            }
            if ui.add(Button::new("Cancel")).clicked() {
                *todo = Some(Todo::Cancel);
            }
        });
    });
}

/// `passphraseChangeHtml`: collapsed form, both new entries must match.
fn change_form(ui: &mut Ui, which: Which, f: &mut [String; 3], todo: &mut Option<Todo>) {
    let what = if which == Which::Cui {
        "CUI passphrase"
    } else {
        "passphrase"
    };
    let id = ui.scope_id().with(("ppass", which.id()));
    let open = ui.data(|d| d.get_temp(id).unwrap_or(false));
    let r = icon_btn(ui, "shield", &format!("Change {what}"), ButtonKind::Default);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_expanded(open));
    if r.clicked() {
        ui.data_mut(|d| d.insert_temp(id, !open));
    }
    if !open {
        return;
    }
    let hello = if which == Which::Main {
        " Windows Hello / Touch ID unlock keeps working."
    } else {
        ""
    };
    let text = format!(
        "Your store's key stays the same; it is re-sealed under the new {what}, and the old one stops opening the store.{hello}"
    );
    note_rich(ui, NoteTone::Plain, "info", &[Span::T(&text)]);
    let [cur, new, conf] = f;
    // As wide as the last field, which shares its row with the button (ADR-0633).
    let full = field_width(ui, trail_width(ui, &[&[("shield", "Change")]]));
    let name = format!("Current {what}");
    ui.add(TextInput::new(cur, &name).hint(&name).secret().width(full));
    let name = format!("New {what}");
    let hint = format!("{name} (min 8 chars)");
    ui.add(TextInput::new(new, &name).hint(&hint).secret().width(full));
    let name = format!("Confirm new {what}");
    if !pass_row(ui, conf, (&name, &name), "Change", ButtonKind::Ok).1 {
        return;
    }
    let warn = |title, desc| Todo::Toast(toast(title, desc, 3000.0).tone(ToastTone::Warn));
    *todo = Some(if cur.is_empty() || new.is_empty() {
        warn(
            "Fill in both passphrases",
            "Enter the current one and the new one.",
        )
    } else if new != conf {
        warn(
            "The new passphrases don't match",
            "Type the new passphrase the same way twice.",
        )
    } else {
        let body = json!({ "which": which.id(), "current": cur.as_str(), "next": new.as_str() });
        Todo::Send(Act::Pass(which), "/api/personal/passphrase", body)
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
    let (st, confirm) = (v.st, &v.confirm);
    ui.add_space(3.0);
    dashed_rule(ui);
    ui.add_space(6.0);
    let configured = b(st, "cuiConfigured");
    if !configured {
        note_icon(
            ui,
            "shield",
            "The CUI compartment uses a **separate encrypted store** with its **own passphrase** (recommended distinct from your main one). Create it to start storing CUI in isolation.",
        );
        let names = ("New CUI passphrase", "New CUI passphrase (min 8)");
        let (r, click) = pass_row(ui, pass, names, "Create CUI store", ButtonKind::Danger);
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
        let text =
            "CUI store unlocked for this session. It auto-locks when you switch away from CUI.";
        note_rich(ui, NoteTone::Ok, "check", &[Span::T(text)]);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            if tooltip(
                icon_btn(ui, "shield", "Lock CUI", ButtonKind::Default),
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
        note_icon(
            ui,
            "shield",
            "The CUI store is **locked** (it locks whenever CUI isn't selected). Enter its passphrase to unlock it for this session.",
        );
        let name = "CUI passphrase";
        let (r, click) = pass_row(ui, pass, (name, name), "Unlock CUI", ButtonKind::Danger);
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
        change_form(ui, Which::Cui, change, todo);
    }
}

/// `.pscope-cui`'s dashed top line.
fn dashed_rule(ui: &mut Ui) {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), 1.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let ink = mix(l.red, 0.3, l.line_soft);
    let ends = [rect.left_center(), rect.right_center()];
    let line = egui::Shape::dashed_line(&ends, Stroke::new(1.0, ink), 3.0, 3.0);
    ui.painter().extend(line);
}

fn destroy_button(ui: &mut Ui, todo: &mut Option<Todo>) {
    let r = icon_btn(ui, "close", "Destroy CUI records", ButtonKind::Danger);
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
