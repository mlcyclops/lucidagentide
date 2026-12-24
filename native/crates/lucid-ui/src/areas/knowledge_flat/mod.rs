// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The flat knowledge graph view (`desktop/renderer/app.ts` `renderKnowledge`, `graph.ts`): the
//! personal graph, the code graph and a named KG, with find, relate, forget, the views and data
//! menus, the KG picker, the Role KG Packs catalog and the system resource guard. What is not here
//! yet is listed in `PORTING.md` beside this file.

mod canvas;
mod menus;

use std::collections::{HashMap, HashSet};

use egui::{RichText, ScrollArea, TextEdit, Ui, UiBuilder, vec2};
use lucid_api::knowledge::{CodeGraphView, KbGraphView, KgListView, encode_uri_component};
use lucid_api::personal::{PersonalGraphData, PersonalStatus};
use lucid_ui_kit::parts::keyed;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button, one_line_label};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use self::canvas::{Canvas, CanvasEvent, Marks};
use super::settings::fetch::Call;
use super::settings::security::perf_tier::{
    CapNode, PerfSignals, Power, cap_graph, graph_opts, normalize_perf_mode, resolve_tier,
};
use super::settings::security::system_guard::{
    GuardAction, SystemStatus, guard_blocked_ui, resource_panel_ui, system_status,
};
use super::{Area, AreaCtx, AreaId, EngineCall};
use crate::areas::settings::form::clicked_once;
use crate::kg::ops::{self, Edge, Fact, GraphData, Node};
use crate::kg_picker::{GraphMode, KgViewState};

/// Creates this area.
pub fn area() -> Box<dyn Area> {
    Box::new(Knowledge::default())
}

/// The preference the renderer keeps the performance mode under (`perf_tier.ts`).
const PERF_KEY: &str = "lucid.perfMode";

/// One fact as the side panel shows it.
struct FactText {
    statement: String,
    trust: String,
    confidence: f64,
}

/// The graph on the canvas: what the ops functions work on, plus what only the view reads.
#[derive(Default)]
struct Shown {
    graph: GraphData,
    kinds: HashMap<String, String>,
    facts: HashMap<String, FactText>,
}

impl From<PersonalGraphData> for Shown {
    fn from(d: PersonalGraphData) -> Self {
        let mut s = Self::default();
        for n in d.nodes {
            s.kinds.insert(n.id.clone(), n.kind);
            s.graph.nodes.push(Node {
                id: n.id,
                name: n.name,
                count: n.count,
            });
        }
        s.graph.edges = d
            .edges
            .into_iter()
            .map(|e| Edge {
                from: e.from,
                to: e.to,
                relation: e.relation,
            })
            .collect();
        for f in d.facts {
            s.graph.facts.push(Fact {
                id: f.id.clone(),
                entity_id: f.entity_id,
            });
            s.facts.insert(
                f.id,
                FactText {
                    statement: f.statement,
                    trust: f.trust,
                    confidence: f.confidence,
                },
            );
        }
        s
    }
}

impl From<CodeGraphView> for Shown {
    fn from(d: CodeGraphView) -> Self {
        let mut s = Self::default();
        for n in d.nodes {
            s.kinds.insert(n.id.clone(), n.kind);
            s.graph.nodes.push(Node {
                id: n.id,
                name: n.name,
                count: n.count,
            });
        }
        s.graph.edges = d
            .edges
            .into_iter()
            .map(|e| Edge {
                from: e.from,
                to: e.to,
                relation: e.relation,
            })
            .collect();
        s
    }
}

/// A named KG's pages and links (`kb_graph_data.ts`).
impl From<KbGraphView> for Shown {
    fn from(g: KbGraphView) -> Self {
        let mut s = Self::default();
        let mut degree: HashMap<&str, u64> = HashMap::new();
        for l in &g.links {
            *degree.entry(&l.from_page_id).or_default() += 1;
            *degree.entry(&l.to_page_id).or_default() += 1;
        }
        for p in &g.pages {
            s.kinds.insert(p.page_id.clone(), p.kind.clone());
            let name = if p.title.is_empty() {
                &p.slug
            } else {
                &p.title
            };
            s.graph.nodes.push(Node {
                id: p.page_id.clone(),
                name: name.clone(),
                count: degree.get(p.page_id.as_str()).copied().unwrap_or(0),
            });
        }
        s.graph.edges = g
            .links
            .into_iter()
            .map(|l| Edge {
                from: l.from_page_id,
                to: l.to_page_id,
                relation: l.relation,
            })
            .collect();
        s
    }
}

/// What a write was, so its reply can be judged and undone.
enum Write {
    Forget(GraphData),
    Relate(GraphData),
    Unrelate(GraphData),
    Activate(String),
}

/// What the canvas says instead of a graph.
#[derive(Default)]
enum Gate {
    #[default]
    Loading,
    Off,
    Locked,
    Empty(&'static str),
    CodeUnbuilt,
    Failed(String),
    Graph,
}

/// The `data` of an engine reply.
fn data<T: DeserializeOwned>(reply: Result<Value, String>) -> Result<T, String> {
    let mut v = reply?;
    serde_json::from_value(v["data"].take())
        .map_err(|_| "The engine sent a reply LUCID could not read.".to_owned())
}

fn send(ctx: &AreaCtx<'_>, call: EngineCall) -> Call {
    let mut c = Call::default();
    c.send(ctx, call);
    c
}

fn post(ctx: &AreaCtx<'_>, path: &str, body: &Value) -> Call {
    send(ctx, EngineCall::post(path, body.to_string()))
}

fn failure(title: &str, reply: &Result<Value, String>) -> Option<ToastOpts> {
    let d = reply.as_ref().ok().map(|v| &v["data"]);
    if d.is_some_and(|d| d["ok"].as_bool() == Some(true)) {
        return None;
    }
    let why = d.and_then(|d| d["error"].as_str()).unwrap_or("Try again.");
    Some(
        ToastOpts::new(title, why)
            .timeout(4000.0)
            .tone(ToastTone::Danger),
    )
}

#[derive(Default)]
struct Knowledge {
    /// The pass this view was last drawn in; a gap means it was reopened.
    drawn: Option<u64>,
    mode: Option<GraphMode>,
    status: Call,
    system: Call,
    load: Call,
    kbs: Call,
    writes: Vec<(Call, Write)>,
    scope: String,
    blocked: Option<SystemStatus>,
    resources: bool,
    kg_list: Option<KgListView>,
    gate: Gate,
    shown: Shown,
    canvas: Canvas,
    /// Nodes drawn when the tier caps the graph.
    capped: Option<usize>,
    positions: HashMap<String, HashMap<String, (f64, f64)>>,
    query: String,
    selected: Option<String>,
    relate: bool,
    picks: Vec<String>,
    label: String,
    /// Relationships of a chain still unanswered, and how many landed.
    chain: (usize, usize),
    menus: menus::Menus,
}

/// Never prints what the graph holds.
impl std::fmt::Debug for Knowledge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Knowledge")
            .field("mode", &self.mode)
            .field("nodes", &self.shown.graph.nodes.len())
            .finish_non_exhaustive()
    }
}

impl Knowledge {
    fn mode(&self) -> GraphMode {
        self.mode.unwrap_or(GraphMode::Personal)
    }

    /// Reads the current graph again, from the status gate down.
    fn open(&mut self, ctx: &AreaCtx<'_>) {
        self.gate = Gate::Loading;
        self.blocked = None;
        self.selected = None;
        match self.mode() {
            GraphMode::Personal => {
                self.status.send(ctx, EngineCall::get("/api/personal"));
            }
            GraphMode::Code => {
                self.load
                    .send(ctx, EngineCall::get("/api/codegraph?level=file"));
            }
            GraphMode::Kb => self.load_kb(ctx),
        }
    }

    fn load_kb(&mut self, ctx: &AreaCtx<'_>) {
        let path = match self.kg_list.as_ref().and_then(|l| l.active_id.as_deref()) {
            Some(id) => format!("/api/kb/graph?kgId={}", encode_uri_component(id)),
            None => "/api/kb/graph".to_owned(),
        };
        self.load.send(ctx, EngineCall::get(path));
    }

    fn set_mode(&mut self, ctx: &AreaCtx<'_>, mode: GraphMode) {
        self.keep_positions();
        self.canvas = Canvas::default();
        self.shown = Shown::default();
        self.relate = false;
        self.picks.clear();
        self.query.clear();
        self.scope.clear();
        self.mode = Some(mode);
        self.open(ctx);
    }

    /// Names the graph on the canvas, so each keeps its own positions.
    fn layout_key(&self) -> String {
        match self.mode() {
            GraphMode::Personal => "personal".to_owned(),
            GraphMode::Code => "code".to_owned(),
            GraphMode::Kb => format!(
                "kb:{}",
                self.kg_list
                    .as_ref()
                    .and_then(|l| l.active_id.as_deref())
                    .unwrap_or_default()
            ),
        }
    }

    fn keep_positions(&mut self) {
        let seen = self.canvas.positions();
        if !seen.is_empty() {
            self.positions.insert(self.layout_key(), seen);
        }
    }

    /// Lays the shown graph out again, capped for the performance tier, keeping positions.
    fn remount(&mut self, ctx: &AreaCtx<'_>) {
        let cores = std::thread::available_parallelism()
            .ok()
            .and_then(|n| u32::try_from(n.get()).ok())
            .map(f64::from);
        let tier = resolve_tier(
            normalize_perf_mode(ctx.prefs().get(PERF_KEY).as_deref()),
            &PerfSignals {
                power: Power::Ac,
                cores,
                reduced_motion: false,
                gpu: None,
            },
        );
        let knobs = graph_opts(tier);
        let graph = &self.shown.graph;
        let nodes: Vec<CapNode> = graph
            .nodes
            .iter()
            .map(|n| CapNode {
                id: n.id.clone(),
                count: f64::from(u32::try_from(n.count).unwrap_or(u32::MAX)),
            })
            .collect();
        let edges: Vec<(String, String)> = graph
            .edges
            .iter()
            .map(|e| (e.from.clone(), e.to.clone()))
            .collect();
        let (kept_nodes, kept_edges, dropped) = cap_graph(&nodes, &edges, knobs.node_cap);
        let drawn = GraphData {
            nodes: kept_nodes.iter().map(|&i| graph.nodes[i].clone()).collect(),
            edges: kept_edges.iter().map(|&i| graph.edges[i].clone()).collect(),
            facts: Vec::new(),
        };
        self.capped = (dropped > 0).then_some(drawn.nodes.len());
        let mut seen = self
            .positions
            .get(&self.layout_key())
            .cloned()
            .unwrap_or_default();
        seen.extend(self.canvas.positions());
        let mut next = Canvas::mount(&drawn, &self.shown.kinds, &seen, knobs);
        next.keep_camera(&self.canvas);
        self.canvas = next;
    }

    fn show(&mut self, ctx: &AreaCtx<'_>, shown: Shown, empty: &'static str) {
        self.shown = shown;
        if self.shown.graph.nodes.is_empty() {
            self.gate = Gate::Empty(empty);
        } else {
            self.gate = Gate::Graph;
            self.remount(ctx);
        }
    }

    /// Lands whatever replies arrived.
    fn poll(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.status.poll() {
            match data::<PersonalStatus>(r) {
                Ok(s) => {
                    self.scope = format!("\u{b7} {}", menus::scope_word(s.scope));
                    if !s.enabled {
                        self.gate = Gate::Off;
                    } else if !s.unlocked {
                        self.gate = Gate::Locked;
                    } else {
                        // The guard runs before the decrypt, so a pause skips that cost too.
                        self.system.send(ctx, EngineCall::get("/api/system"));
                    }
                }
                Err(why) => self.gate = Gate::Failed(why),
            }
        }
        if let Some(r) = self.system.poll() {
            // Fail-open: no profile evidence never blocks.
            let sys = r.ok().and_then(|v| system_status(&v["data"]));
            match sys {
                Some(s) if s.level == "blocked" => self.blocked = Some(s),
                _ => {
                    self.blocked = None;
                    self.resources = false;
                    self.gate = Gate::Loading;
                    self.load.send(ctx, EngineCall::get("/api/personal/graph"));
                }
            }
        }
        if let Some(r) = self.load.poll() {
            self.landed(ctx, r);
        }
        if let Some(r) = self.kbs.poll() {
            match data::<KgListView>(r) {
                Ok(list) => {
                    if let Some(e) = &list.error {
                        ctx.toast(
                            ToastOpts::new("That didn't work", e.as_str())
                                .timeout(4000.0)
                                .tone(ToastTone::Danger),
                        );
                    }
                    self.kg_list = Some(list);
                }
                Err(why) => ctx.toast(
                    ToastOpts::new("Knowledge graphs unavailable", why)
                        .timeout(4000.0)
                        .tone(ToastTone::Danger),
                ),
            }
        }
        self.poll_writes(ctx);
        self.menus.poll(ctx);
    }

    fn landed(&mut self, ctx: &AreaCtx<'_>, r: Result<Value, String>) {
        match self.mode() {
            GraphMode::Personal => match data::<PersonalGraphData>(r) {
                Ok(d) => self.show(
                    ctx,
                    d.into(),
                    "Nothing learned yet. It remembers durable facts about you, not what we discuss.",
                ),
                Err(why) => self.gate = Gate::Failed(why),
            },
            GraphMode::Code => match data::<CodeGraphView>(r) {
                Ok(d) if !d.ingested => self.gate = Gate::CodeUnbuilt,
                Ok(d) => self.show(ctx, d.into(), "No source files were found in this workspace."),
                Err(why) => self.gate = Gate::Failed(why),
            },
            GraphMode::Kb => match data::<Option<KbGraphView>>(r) {
                Ok(Some(d)) => self.show(ctx, d.into(), "This knowledge graph has no pages yet."),
                Ok(None) => self.gate = Gate::Empty("This knowledge graph has no pages yet."),
                Err(why) => self.gate = Gate::Failed(why),
            },
        }
    }

    fn poll_writes(&mut self, ctx: &AreaCtx<'_>) {
        let mut at = 0;
        while at < self.writes.len() {
            let Some(r) = self.writes[at].0.poll() else {
                at += 1;
                continue;
            };
            let (_, write) = self.writes.remove(at);
            let (title, before) = match write {
                Write::Activate(id) => {
                    self.activated(ctx, &id, r);
                    continue;
                }
                Write::Forget(before) => ("Couldn't forget that", before),
                Write::Unrelate(before) => ("Couldn't remove that", before),
                Write::Relate(before) => {
                    self.chain.0 = self.chain.0.saturating_sub(1);
                    if failure("", &r).is_none() {
                        self.chain.1 += 1;
                    }
                    if self.chain.0 == 0 && self.chain.1 > 0 {
                        let title = match self.chain.1 {
                            1 => "Related".to_owned(),
                            n => format!("{n} relationships added"),
                        };
                        ctx.toast(
                            ToastOpts::new(title, "Saved to your private graph.").timeout(2400.0),
                        );
                        self.chain.1 = 0;
                    }
                    ("Couldn't relate those", before)
                }
            };
            let forgot = title == "Couldn't forget that";
            if forgot && failure(title, &r).is_none() {
                ctx.toast(
                    ToastOpts::new("Forgotten", "The agent will stop recalling that fact.")
                        .timeout(2000.0),
                );
            }
            if let Some(t) = failure(title, &r) {
                ctx.toast(t);
                self.shown.graph = before;
                self.remount(ctx);
            }
        }
    }

    fn activated(&mut self, ctx: &AreaCtx<'_>, id: &str, r: Result<Value, String>) {
        match data::<KgListView>(r) {
            Ok(list) if list.error.is_none() && list.active_id.as_deref() == Some(id) => {
                self.kg_list = Some(list);
                self.set_mode(ctx, GraphMode::Kb);
            }
            other => {
                let why = other.ok().and_then(|l| l.error).unwrap_or_else(|| {
                    "Couldn't select that graph. Your previous KG is unchanged.".to_owned()
                });
                ctx.toast(
                    ToastOpts::new("KG not activated", why)
                        .timeout(5000.0)
                        .tone(ToastTone::Danger),
                );
            }
        }
    }

    fn forget(&mut self, ctx: &AreaCtx<'_>, fact: &str) {
        let before = self.shown.graph.clone();
        let (next, removed) = ops::apply_forget(&before, fact);
        self.shown.graph = next;
        if removed.is_some() && removed == self.selected {
            self.selected = None;
        }
        self.remount(ctx);
        let call = post(ctx, "/api/personal/forget", &json!({ "factId": fact }));
        self.writes.push((call, Write::Forget(before)));
    }

    fn unrelate(&mut self, ctx: &AreaCtx<'_>, e: &Edge) {
        let before = self.shown.graph.clone();
        let Some(next) = ops::remove_edge_optimistic(&before, &e.from, &e.to, &e.relation) else {
            return;
        };
        self.shown.graph = next;
        self.remount(ctx);
        let body = json!({ "from": e.from, "to": e.to, "relation": e.relation });
        self.writes.push((
            post(ctx, "/api/personal/unrelate", &body),
            Write::Unrelate(before),
        ));
    }

    fn relate_pairs(&mut self, ctx: &AreaCtx<'_>, pairs: &[(String, String)]) {
        let relation = ops::resolve_relation_label(Some(&self.label));
        for (from, to) in pairs {
            let before = self.shown.graph.clone();
            // An edge already there is still sent: the engine answers with the existing one.
            if let Some(next) = ops::add_edge_optimistic(&before, from, to, &relation) {
                self.shown.graph = next;
            }
            let body = json!({ "from": from, "to": to, "relation": relation });
            self.writes.push((
                post(ctx, "/api/personal/relate", &body),
                Write::Relate(before),
            ));
            self.chain.0 += 1;
        }
        self.remount(ctx);
    }

    fn header(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let mut scope = self.scope.clone();
            if let Some(shown) = self.capped {
                scope = format!(
                    "{scope} \u{b7} top {shown} of {} nodes",
                    self.shown.graph.nodes.len()
                );
            }
            ui.label(RichText::new(scope.trim()).weak());
            let find = ui.add(
                TextEdit::singleline(&mut self.query)
                    .desired_width(180.0)
                    .hint_text("Find a node\u{2026}"),
            );
            find.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Find a node")
            });
            if find.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.query.clear();
            }
            let name = self.kg_list.as_ref().and_then(|l| {
                let id = l.active_id.as_deref()?;
                l.kgs.iter().find(|k| k.kg_id == id).map(|k| k.name.clone())
            });
            let state = KgViewState {
                relate_on: self.relate,
                mode: self.mode(),
                kb_name: name.as_deref(),
            };
            match self.menus.buttons(ui, ctx, &state, self.kg_list.as_ref()) {
                Some(menus::Pick::Relate) => {
                    self.relate = !self.relate;
                    self.picks.clear();
                }
                Some(menus::Pick::Code) => {
                    let next = if self.mode() == GraphMode::Code {
                        GraphMode::Personal
                    } else {
                        GraphMode::Code
                    };
                    self.set_mode(ctx, next);
                }
                Some(menus::Pick::Kb) => self.kbs.send(ctx, EngineCall::get("/api/kb/list")),
                Some(menus::Pick::Kg(id)) => {
                    let active = self.kg_list.as_ref().and_then(|l| l.active_id.as_deref());
                    if self.mode() == GraphMode::Kb && active == Some(id.as_str()) {
                        // Picking the graph already shown goes back to Personal.
                        self.set_mode(ctx, GraphMode::Personal);
                    } else {
                        let call = post(ctx, "/api/kb/activate", &json!({ "kgId": id }));
                        self.writes.push((call, Write::Activate(id)));
                    }
                }
                None => {}
            }
        });
        if self.relate && self.mode() == GraphMode::Personal {
            ui.label(RichText::new("Drag a node onto another, or click nodes then Relate.").weak());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let label = ui.add(
                    TextEdit::singleline(&mut self.label)
                        .desired_width(160.0)
                        .char_limit(40)
                        .hint_text("related"),
                );
                label.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Relationship name")
                });
                let go = ui
                    .add_enabled_ui(self.picks.len() >= 2, |ui| button(ui, "Relate"))
                    .inner
                    .clicked();
                if button(ui, "Clear").clicked() {
                    self.picks.clear();
                }
                if !self.picks.is_empty() {
                    one_line_label(ui, &format!("{} selected", self.picks.len()));
                }
                if go {
                    let pairs = ops::chain_pairs(&self.picks);
                    self.picks.clear();
                    self.relate_pairs(ctx, &pairs);
                }
            });
        }
    }

    fn body(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        if let Some(s) = &self.blocked {
            match guard_blocked_ui(ui, s, "knowledge graph") {
                Some(GuardAction::ShowPanel) => self.resources = true,
                Some(GuardAction::Recheck) => {
                    self.system
                        .send(ctx, EngineCall::get("/api/system?fresh=1"));
                }
                None => {}
            }
            return;
        }
        let note = match &self.gate {
            Gate::Graph => return self.graph(ui, ctx),
            Gate::Loading if self.mode() == GraphMode::Personal => "Decrypting your graph\u{2026}",
            Gate::Loading => "Loading the graph\u{2026}",
            Gate::Off => {
                "Personalization is off. Your knowledge graph is built from it. Turn it on in Settings, Personalization."
            }
            Gate::Locked => {
                "Your store is locked or not set up. Unlock it in Settings, Personalization."
            }
            Gate::Empty(why) => why,
            Gate::CodeUnbuilt => "The code graph has not been built for this workspace.",
            Gate::Failed(why) => why.as_str(),
        };
        ui.label(note);
        match self.gate {
            Gate::Off | Gate::Locked => {
                if button(ui, "Open Settings").clicked() {
                    ctx.open(AreaId::Settings);
                }
            }
            Gate::CodeUnbuilt => {
                if button(ui, "Build code graph").clicked() {
                    self.gate = Gate::Loading;
                    self.load = post(ctx, "/api/codegraph", &json!({ "level": "file" }));
                }
            }
            Gate::Failed(_) if button(ui, "Try again").clicked() => self.open(ctx),
            _ => {}
        }
    }

    fn graph(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let rect = ui.available_rect_before_wrap();
        let side = if self.selected.is_some() {
            (rect.width() * 0.36).clamp(220.0, 320.0)
        } else {
            0.0
        };
        let (mut left, mut right) = (rect, rect);
        left.max.x -= if side > 0.0 { side + 12.0 } else { 0.0 };
        right.min.x = rect.max.x - side;
        let matched: HashSet<String> = ops::match_nodes(&self.shown.graph.nodes, &self.query);
        let marks = Marks {
            selected: self.selected.as_deref(),
            matched: &matched,
            relate: self.relate && self.mode() == GraphMode::Personal,
            picks: &self.picks,
        };
        let event = ui
            .scope_builder(UiBuilder::new().max_rect(left), |ui| {
                self.canvas.ui(ui, ctx.palette(), &marks)
            })
            .inner;
        if side > 0.0 {
            ui.scope_builder(UiBuilder::new().max_rect(right), |ui| self.side(ui, ctx));
        }
        match event {
            Some(CanvasEvent::Select(id)) => self.selected = id,
            Some(CanvasEvent::Pick(id)) => self.picks = ops::toggle_pick(&self.picks, &id),
            Some(CanvasEvent::Relate(from, to)) => self.relate_pairs(ctx, &[(from, to)]),
            None => {}
        }
    }

    /// The selected node: its facts and relationships (`renderKgSide`).
    fn side(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        let Some(node) = self.shown.graph.nodes.iter().find(|n| n.id == id) else {
            self.selected = None;
            return;
        };
        let personal = self.mode() == GraphMode::Personal;
        let mut forget = None;
        let mut unrelate = None;
        ScrollArea::vertical().id_salt("kg-side").show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(RichText::new(self.shown.kinds.get(&id).map_or("", String::as_str)).weak());
            ui.label(RichText::new(node.name.as_str()).strong());
            let mine = self.shown.graph.facts.iter().filter(|f| f.entity_id == id);
            let mut any = false;
            for f in mine {
                let Some(text) = self.shown.facts.get(&f.id) else {
                    continue;
                };
                any = true;
                ui.separator();
                ui.label(text.statement.as_str());
                // The graph is read again while the panel is open: a press stays with its fact.
                keyed(ui, ("fact", &f.id), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let conf = text.confidence * 100.0;
                        one_line_label(ui, &format!("{} \u{b7} conf {conf:.0}%", text.trust));
                        if clicked_once(&button(ui, "forget")) {
                            forget = Some(f.id.clone());
                        }
                    });
                });
            }
            if personal && !any {
                ui.label(RichText::new("No active facts.").weak());
            }
            let name_of = |nid: &str| {
                self.shown
                    .graph
                    .nodes
                    .iter()
                    .find(|n| n.id == nid)
                    .map_or("(removed)", |n| n.name.as_str())
            };
            let edges: Vec<&Edge> = self
                .shown
                .graph
                .edges
                .iter()
                .filter(|e| e.from == id || e.to == id)
                .collect();
            if !edges.is_empty() {
                ui.separator();
                ui.label(RichText::new("Relationships").weak());
            }
            for e in edges {
                let (way, other) = if e.from == id {
                    ("to", &e.to)
                } else {
                    ("from", &e.from)
                };
                keyed(ui, ("edge", &e.from, &e.to, &e.relation), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        // The button first, so a long name truncates instead of pushing it out.
                        if personal && clicked_once(&button(ui, "Remove")) {
                            unrelate = Some(e.clone());
                        }
                        one_line_label(ui, &format!("{way} {} ({})", name_of(other), e.relation));
                    });
                });
            }
        });
        if let Some(f) = forget {
            self.forget(ctx, &f);
        }
        if let Some(e) = unrelate {
            self.unrelate(ctx, &e);
        }
    }

    fn resource_modal(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let Some(s) = self.blocked.as_ref().filter(|_| self.resources) else {
            return;
        };
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("kg-resources")).show(ui.ctx(), |ui| {
            ui.set_max_width(440.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            let action = resource_panel_ui(ui, ctx.palette(), s);
            close = button(ui, "Close").clicked();
            action
        });
        if modal.inner == Some(GuardAction::Recheck) {
            self.system
                .send(ctx, EngineCall::get("/api/system?fresh=1"));
        }
        if close || modal.should_close() {
            self.resources = false;
        }
    }
}

impl Area for Knowledge {
    fn id(&self) -> AreaId {
        AreaId::KnowledgeFlat
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.poll(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_frame_nr();
        if self.drawn.is_none_or(|last| pass.saturating_sub(last) > 1) {
            self.keep_positions();
            self.open(ctx);
        }
        self.drawn = Some(pass);
        self.poll(ctx);
        self.header(ui, ctx);
        ui.add_space(8.0);
        self.body(ui, ctx);
        self.resource_modal(ui, ctx);
        self.menus.modals(ui, ctx);
    }
}
