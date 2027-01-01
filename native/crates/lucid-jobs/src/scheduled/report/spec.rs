// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `normalizeSpec` of `tools/sketch/spec.ts`, without what a report does not draw: the
//! diagram's title and subtitle, and the warnings.

use std::collections::{HashMap, HashSet};

use lucid_session::util::js_trim;
use serde_json::{Map, Value};

use crate::js;

const MAX_NODES: usize = 200;
const MAX_EDGES: usize = 400;
const MAX_ZONES: usize = 40;
const MAX_LABEL: usize = 80;
const MAX_EDGE_LABEL: usize = 32;
const MAX_ID: usize = 40;
const MAX_HEROES: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Rect,
    Ellipse,
    Diamond,
    Cylinder,
    Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dash {
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Route {
    Curved,
    Elbow,
    Straight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arrow {
    End,
    Both,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Dir {
    Lr,
    Tb,
}

#[derive(Debug)]
pub(super) struct Node {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub shape: Shape,
    /// `#rrggbb`.
    pub color: String,
    pub hatched: bool,
    pub cross: bool,
    pub step: Option<f64>,
}

#[derive(Debug)]
pub(super) struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub label: String,
    pub dash: Dash,
    pub route: Route,
    pub arrow: Arrow,
    pub color: Option<String>,
    pub step: Option<f64>,
}

#[derive(Debug)]
pub(super) struct Zone {
    pub id: String,
    pub label: String,
    pub color: String,
    pub nodes: Vec<String>,
}

#[derive(Debug)]
pub(super) struct Spec {
    /// `None` is "auto".
    pub direction: Option<Dir>,
    pub seed: f64,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub zones: Vec<Zone>,
    /// (color, label).
    pub legend: Vec<(String, String)>,
}

/// The palette: name, color, what a node of it is.
pub(super) const PALETTE: [(&str, &str, &str); 7] = [
    ("blue", "#0070f3", "Client / API"),
    ("purple", "#7928ca", "Orchestrator / LLM"),
    ("emerald", "#10b981", "Compute / service"),
    ("cyan", "#06b6d4", "Cache / data"),
    ("amber", "#f59e0b", "Queue / eval"),
    ("rose", "#ef4444", "Alert / risk"),
    ("carbon", "#171717", "Neutral"),
];

const BLUE: &str = PALETTE[0].1;
const PURPLE: &str = PALETTE[1].1;
const EMERALD: &str = PALETTE[2].1;
const CYAN: &str = PALETTE[3].1;
const AMBER: &str = PALETTE[4].1;
const CARBON: &str = PALETTE[6].1;

fn is_unsafe(c: char) -> bool {
    matches!(
        c,
        '\0'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{fffe}'
            | '\u{ffff}'
    )
}

fn clean_text(v: Option<&Value>) -> String {
    let s = match v {
        Some(Value::Number(n)) => return n.as_f64().map_or_else(String::new, js::number_to_string),
        Some(Value::String(s)) => s,
        _ => return String::new(),
    };
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars().filter(|&c| !is_unsafe(c)) {
        if c == ' ' || c == '\t' {
            gap = true;
            continue;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
        }
        out.push(c);
    }
    if gap {
        out.push(' ');
    }
    js_trim(&out).to_owned()
}

/// At most `max` chars, the last one an ellipsis when text was cut.
fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let head: String = s.chars().take(max - 1).collect();
    format!("{}\u{2026}", head.trim_end_matches(js::is_ws))
}

/// Every run of newlines as one space.
fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut gap = false;
    for c in s.chars() {
        if c == '\n' {
            gap = true;
            continue;
        }
        if std::mem::take(&mut gap) {
            out.push(' ');
        }
        out.push(c);
    }
    if gap {
        out.push(' ');
    }
    out
}

/// `sanitizeId`: letters, digits, `_` and `-`, at most 40; `fallback` when nothing survives.
pub(super) fn sanitize_id(s: &str, fallback: &str) -> String {
    let cleaned = clean_text(Some(&Value::String(s.to_owned())));
    let mut out = String::new();
    let mut gap = false;
    for c in cleaned.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            if std::mem::take(&mut gap) {
                out.push('_');
            }
            out.push(c);
        } else {
            gap = true;
        }
    }
    if gap {
        out.push('_');
    }
    let trimmed = out.trim_matches('_');
    let cut = &trimmed[..trimmed.len().min(MAX_ID)];
    if cut.is_empty() { fallback } else { cut }.to_owned()
}

fn unique_id(base: &str, used: &mut HashSet<String>) -> String {
    let mut id = base.to_owned();
    let mut n = 2usize;
    while used.contains(&id) {
        // The base is ASCII: it came from `sanitize_id` or is a fallback.
        id = format!("{}_{n}", &base[..base.len().min(MAX_ID - 4)]);
        n += 1;
    }
    used.insert(id.clone());
    id
}

type Obj = Map<String, Value>;

/// The first of `keys` that is there and not null.
fn first<'a>(o: &'a Obj, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|&k| o.get(k).filter(|v| !v.is_null()))
}

fn role_word(s: &str) -> Option<&'static str> {
    Some(match s {
        "blue" | "client" | "api" | "web" | "ui" | "frontend" | "user" | "browser" => BLUE,
        "purple" | "orchestrator" | "llm" | "ai" | "agent" | "model" | "brain" => PURPLE,
        "emerald" | "compute" | "service" | "worker" | "backend" | "server" | "engine" => EMERALD,
        "cyan" | "cache" | "data" | "database" | "db" | "store" | "storage" | "teal" => CYAN,
        "amber" | "queue" | "eval" | "evaluation" | "event" | "stream" | "async" => AMBER,
        "rose" | "alert" | "error" | "risk" | "danger" | "security" | "warning" => PALETTE[5].1,
        "carbon" | "neutral" | "default" | "external" => CARBON,
        _ => return None,
    })
}

fn css_rgb(s: &str) -> Option<(i32, i32, i32)> {
    Some(match s {
        "red" => (255, 0, 0),
        "green" => (0, 128, 0),
        "lime" => (0, 255, 0),
        "navy" => (0, 0, 128),
        "aqua" => (0, 255, 255),
        "orange" => (255, 165, 0),
        "yellow" => (255, 255, 0),
        "gold" => (255, 215, 0),
        "pink" => (255, 105, 180),
        "magenta" | "fuchsia" => (255, 0, 255),
        "violet" => (138, 43, 226),
        "indigo" => (75, 0, 130),
        "lavender" => (180, 140, 230),
        "brown" => (165, 42, 42),
        "maroon" => (128, 0, 0),
        "olive" => (128, 128, 0),
        "coral" => (255, 127, 80),
        "salmon" => (250, 128, 114),
        "crimson" => (220, 20, 60),
        "turquoise" => (64, 224, 208),
        "skyblue" => (135, 206, 235),
        "mint" => (60, 200, 140),
        "orchid" => (218, 112, 214),
        "tomato" => (255, 99, 71),
        "lightblue" => (100, 170, 255),
        _ => return None,
    })
}

fn nearest_palette((r, g, b): (i32, i32, i32)) -> &'static str {
    if r.max(g).max(b) - r.min(g).min(b) < 28 {
        return CARBON;
    }
    let channel = |hex: &str, at: usize| i32::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0);
    let mut best = (i32::MAX, BLUE);
    for (name, hex, _) in PALETTE {
        if name == "carbon" {
            continue;
        }
        let d = (channel(hex, 1) - r).pow(2)
            + (channel(hex, 3) - g).pow(2)
            + (channel(hex, 5) - b).pow(2);
        if d < best.0 {
            best = (d, hex);
        }
    }
    best.1
}

/// A palette name, role word, CSS color name or `#rgb`/`#rrggbb` as `#rrggbb`.
fn resolve_color(v: Option<&Value>) -> Option<String> {
    let s = clean_text(v).to_lowercase();
    if s.is_empty() {
        return None;
    }
    if let Some(h) = s.strip_prefix('#')
        && (h.len() == 3 || h.len() == 6)
        && h.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        let full: String = if h.len() == 3 {
            h.chars().flat_map(|c| [c, c]).collect()
        } else {
            h.to_owned()
        };
        return Some(format!("#{full}"));
    }
    if let Some(hex) = role_word(&s) {
        return Some(hex.to_owned());
    }
    if matches!(
        s.as_str(),
        "gray" | "grey" | "black" | "white" | "silver" | "slate" | "charcoal" | "dark" | "light"
    ) {
        return Some(CARBON.to_owned());
    }
    css_rgb(&s).map(|rgb| nearest_palette(rgb).to_owned())
}

fn shape_word(s: &str) -> Option<Shape> {
    Some(match s {
        "rect" | "rectangle" | "box" | "square" | "service" | "process" | "component" | "node" => {
            Shape::Rect
        }
        "ellipse" | "circle" | "oval" | "actor" | "entry" | "start" | "end" | "user" | "store" => {
            Shape::Ellipse
        }
        "diamond" | "decision" | "router" | "rhombus" | "gateway" | "choice" | "condition" => {
            Shape::Diamond
        }
        "cylinder" | "database" | "db" | "datastore" | "storage" | "can" => Shape::Cylinder,
        "note" | "sticky" | "comment" | "annotation" | "text" => Shape::Note,
        _ => return None,
    })
}

fn default_color(shape: Shape) -> &'static str {
    match shape {
        Shape::Ellipse => BLUE,
        Shape::Diamond => PURPLE,
        Shape::Rect => EMERALD,
        Shape::Cylinder => CYAN,
        Shape::Note => AMBER,
    }
}

fn direction(v: Option<&Value>) -> Option<Dir> {
    let s: String = clean_text(v)
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_lowercase)
        .collect();
    match s.as_str() {
        "lr" | "horizontal" | "lefttoright" | "rl" => Some(Dir::Lr),
        "tb" | "td" | "vertical" | "toptobottom" | "topdown" | "bt" => Some(Dir::Tb),
        _ => None,
    }
}

fn step_number(v: Option<&Value>) -> Option<f64> {
    let n = match v? {
        Value::String(s) => js::string_to_number(js_trim(s)),
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    (n.is_finite() && n >= 1.0).then(|| js::min(99.0, js::round(n)))
}

fn list<'a>(o: &'a Obj, key: &str) -> &'a [Value] {
    o.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Any JSON a model might write, as a bounded spec.
pub(super) fn normalize_spec(raw: &Value) -> Spec {
    let empty = Map::new();
    let o = raw.as_object().unwrap_or(&empty);
    let mut spec = Spec {
        direction: direction(first(o, &["direction", "layout", "rankdir", "orientation"])),
        seed: o
            .get("seed")
            .and_then(Value::as_f64)
            .map_or(0.0, f64::trunc),
        nodes: Vec::new(),
        edges: Vec::new(),
        zones: Vec::new(),
        legend: Vec::new(),
    };
    let (refs, node_zone) = nodes(o, &mut spec);
    let lookup = |v: Option<&Value>| -> Option<String> {
        let s = clean_text(v);
        refs.get(&s.to_lowercase())
            .or_else(|| refs.get(&sanitize_id(&s, "").to_lowercase()))
            .cloned()
    };
    edges(o, &mut spec, &lookup);
    zones(o, &mut spec, &node_zone, &lookup);
    legend(o, &mut spec);
    spec
}

/// The nodes, what each id, key and title refers to, and the zone each node names.
fn nodes(o: &Obj, spec: &mut Spec) -> (HashMap<String, String>, HashMap<String, String>) {
    let mut used = HashSet::new();
    let mut refs: HashMap<String, String> = HashMap::new();
    let mut node_zone = HashMap::new();
    let mut heroes = 0;
    let register = |refs: &mut HashMap<String, String>, k: String, id: &str| {
        if !k.is_empty() {
            refs.entry(k).or_insert_with(|| id.to_owned());
        }
    };
    for (i, item) in list(o, "nodes").iter().take(MAX_NODES).enumerate() {
        let wrapped;
        let r = if let Some(r) = item.as_object() {
            r
        } else {
            wrapped = Map::from_iter([("title".to_owned(), item.clone())]);
            &wrapped
        };
        let raw_id = clean_text(first(r, &["id", "key", "name"]));
        let label_raw = clean_text(first(r, &["title", "label", "text", "name"]));
        let mut title = label_raw.clone();
        let mut sub = clean_text(first(
            r,
            &[
                "subtitle",
                "sub",
                "description",
                "detail",
                "caption",
                "body",
            ],
        ));
        if sub.is_empty()
            && let Some((head, rest)) = title.split_once('\n')
        {
            js_trim(&rest.replace('\n', " ")).clone_into(&mut sub);
            title = js_trim(head).to_owned();
        }
        let title = one_line(&title);
        let sub = one_line(&sub);
        let source = if raw_id.is_empty() {
            &label_raw
        } else {
            &raw_id
        };
        let id = unique_id(&sanitize_id(source, &format!("n{}", i + 1)), &mut used);
        register(&mut refs, raw_id.to_lowercase(), &id);
        register(&mut refs, sanitize_id(&raw_id, "").to_lowercase(), &id);
        let shape_raw = clean_text(first(r, &["shape", "kind", "type"])).to_lowercase();
        let shape = shape_word(&shape_raw).unwrap_or(Shape::Rect);
        let color = resolve_color(first(r, &["color", "colour", "role", "tone"]))
            .unwrap_or_else(|| default_color(shape).to_owned());
        let fill = clean_text(first(r, &["fill", "hatch", "emphasis"])).to_lowercase();
        let cross = matches!(fill.as_str(), "cross" | "cross-hatch" | "crosshatch");
        let mut hatched = cross
            || matches!(fill.as_str(), "hachure" | "hatch")
            || r.get("hero") == Some(&Value::Bool(true));
        if hatched {
            if heroes >= MAX_HEROES {
                hatched = false;
            } else {
                heroes += 1;
            }
        }
        let zone = clean_text(r.get("zone"));
        if !zone.is_empty() {
            node_zone.insert(id.clone(), zone);
        }
        let title = if title.is_empty() { id.clone() } else { title };
        spec.nodes.push(Node {
            title: clip(&title, MAX_LABEL),
            subtitle: clip(&sub, MAX_LABEL),
            shape,
            color,
            hatched,
            cross: hatched && cross,
            step: step_number(first(r, &["step", "n", "order", "badge"])),
            id,
        });
    }
    // Titles resolve edge ends too, after every id has had its chance.
    for n in &spec.nodes {
        register(&mut refs, n.title.to_lowercase(), &n.id);
    }
    for n in &spec.nodes {
        register(&mut refs, n.id.to_lowercase(), &n.id);
    }
    (refs, node_zone)
}

fn dash_word(s: &str) -> Option<Dash> {
    Some(match s {
        "solid" => Dash::Solid,
        "dashed" | "dash" | "async" | "asynchronous" => Dash::Dashed,
        "dotted" | "dot" | "optional" => Dash::Dotted,
        _ => return None,
    })
}

fn route_word(s: &str) -> Option<Route> {
    Some(match s {
        "curved" | "curve" | "bezier" | "smooth" => Route::Curved,
        "elbow" | "orthogonal" | "step" | "angled" => Route::Elbow,
        "straight" | "line" | "direct" => Route::Straight,
        _ => return None,
    })
}

fn edges(o: &Obj, spec: &mut Spec, lookup: &dyn Fn(Option<&Value>) -> Option<String>) {
    let raw = ["edges", "links", "connections"]
        .iter()
        .find_map(|&k| o.get(k).and_then(Value::as_array))
        .map_or(&[][..], Vec::as_slice);
    let mut seen = HashSet::new();
    for item in raw.iter().take(MAX_EDGES) {
        let wrapped;
        let r = match item {
            Value::Object(r) => r,
            Value::Array(a) => {
                wrapped = ["from", "to", "label"]
                    .into_iter()
                    .zip(a)
                    .map(|(k, v)| (k.to_owned(), v.clone()))
                    .collect();
                &wrapped
            }
            _ => continue,
        };
        let (Some(from), Some(to)) = (
            lookup(first(r, &["from", "source", "src", "a"])),
            lookup(first(r, &["to", "target", "dst", "b"])),
        ) else {
            continue;
        };
        if from == to || !seen.insert(format!("{from}>{to}")) {
            continue;
        }
        let mut dash = Dash::Solid;
        let mut route = Route::Curved;
        for key in ["style", "dash", "line", "route", "routing", "type", "curve"] {
            let word = clean_text(r.get(key)).to_lowercase();
            if let Some(d) = dash_word(&word) {
                dash = d;
            } else if let Some(way) = route_word(&word) {
                route = way;
            }
        }
        let on = |key: &str| r.get(key) == Some(&Value::Bool(true));
        if on("async") || on("dashed") {
            dash = Dash::Dashed;
        }
        if on("dotted") {
            dash = Dash::Dotted;
        }
        let arrow_raw = clean_text(r.get("arrow")).to_lowercase();
        let arrow = if on("bidirectional") || arrow_raw == "both" {
            Arrow::Both
        } else if arrow_raw == "none" {
            Arrow::None
        } else {
            Arrow::End
        };
        spec.edges.push(Edge {
            id: format!("e{}", spec.edges.len() + 1),
            label: clip(
                &one_line(&clean_text(first(r, &["label", "text", "title", "name"]))),
                MAX_EDGE_LABEL,
            ),
            dash,
            route,
            arrow,
            color: resolve_color(r.get("color")),
            step: step_number(first(r, &["step", "n", "order", "badge"])),
            from,
            to,
        });
    }
}

#[derive(Default)]
struct Zones {
    used: HashSet<String>,
    by_ref: HashMap<String, usize>,
    owned: HashSet<String>,
}

impl Zones {
    fn add_member(&mut self, z: &mut Zone, node: String) {
        if self.owned.insert(node.clone()) {
            z.nodes.push(node);
        }
    }

    fn new_zone(
        &mut self,
        spec: &mut Spec,
        raw_id: &str,
        label: &str,
        color: Option<&Value>,
    ) -> usize {
        let source = if raw_id.is_empty() { label } else { raw_id };
        let fallback = format!("z{}", spec.zones.len() + 1);
        let id = unique_id(&sanitize_id(source, &fallback), &mut self.used);
        let shown = if label.is_empty() { &id } else { label };
        let at = spec.zones.len();
        spec.zones.push(Zone {
            label: one_line(&clip(shown, MAX_LABEL)),
            color: resolve_color(color).unwrap_or_default(),
            nodes: Vec::new(),
            id: id.clone(),
        });
        self.by_ref.insert(raw_id.to_lowercase(), at);
        self.by_ref.insert(id.to_lowercase(), at);
        self.by_ref.insert(label.to_lowercase(), at);
        at
    }
}

fn zones(
    o: &Obj,
    spec: &mut Spec,
    node_zone: &HashMap<String, String>,
    lookup: &dyn Fn(Option<&Value>) -> Option<String>,
) {
    let mut state = Zones::default();
    let empty = Map::new();
    for item in list(o, "zones").iter().take(MAX_ZONES) {
        let r = item.as_object().unwrap_or(&empty);
        let raw_id = clean_text(r.get("id"));
        let label = clean_text(first(r, &["label", "title", "name"]));
        let at = state.new_zone(spec, &raw_id, &label, first(r, &["color", "colour"]));
        let members = first(r, &["nodes", "members", "contains", "children"]);
        for m in members.and_then(Value::as_array).into_iter().flatten() {
            if let Some(node) = lookup(Some(m)) {
                state.add_member(&mut spec.zones[at], node);
            }
        }
    }
    let named: Vec<(String, String)> = spec
        .nodes
        .iter()
        .filter_map(|n| node_zone.get(&n.id).map(|z| (n.id.clone(), z.clone())))
        .collect();
    for (node, zone) in named {
        let found = state
            .by_ref
            .get(&zone.to_lowercase())
            .or_else(|| state.by_ref.get(&sanitize_id(&zone, "").to_lowercase()))
            .copied();
        let at = match found {
            Some(at) => at,
            None if spec.zones.len() >= MAX_ZONES => continue,
            None => state.new_zone(spec, &zone, &zone, None),
        };
        state.add_member(&mut spec.zones[at], node);
    }
    spec.zones.retain(|z| !z.nodes.is_empty());
    // Members keep node order; a zone with no color takes its members' most common one.
    let order: HashMap<&str, usize> = spec
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();
    for z in &mut spec.zones {
        z.nodes.sort_by_key(|id| order.get(id.as_str()).copied());
        if z.color.is_empty() {
            let mut tally: Vec<(&str, usize)> = Vec::new();
            for id in &z.nodes {
                let Some(&i) = order.get(id.as_str()) else {
                    continue;
                };
                let c = spec.nodes[i].color.as_str();
                match tally.iter_mut().find(|t| t.0 == c) {
                    Some(t) => t.1 += 1,
                    None => tally.push((c, 1)),
                }
            }
            // A stable sort: of equal counts the first color seen wins.
            tally.sort_by_key(|t| std::cmp::Reverse(t.1));
            tally
                .first()
                .map_or(CARBON, |t| t.0)
                .clone_into(&mut z.color);
        }
    }
}

fn legend(o: &Obj, spec: &mut Spec) {
    match o.get("legend") {
        Some(Value::Bool(true)) => {
            spec.legend = PALETTE
                .iter()
                .filter(|p| spec.nodes.iter().any(|n| n.color == p.1))
                .map(|p| (p.1.to_owned(), p.2.to_owned()))
                .collect();
        }
        Some(Value::Array(items)) => {
            for item in items.iter().take(8) {
                let Some(r) = item.as_object() else { continue };
                let color = resolve_color(first(r, &["color", "colour"]));
                let label = clip(&clean_text(r.get("label")), MAX_LABEL);
                if let Some(color) = color
                    && !label.is_empty()
                {
                    spec.legend.push((color, label));
                }
            }
        }
        _ => {}
    }
}
