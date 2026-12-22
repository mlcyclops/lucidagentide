// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The pure model behind the Agents rail (port of `desktop/renderer/agents_store.ts`).
//!
//! An Agent is a folder. The list is the folders LUCID already knows (Main's folder, the recent
//! workspaces, every live lane's main checkout) plus the ones the user added or kept by renaming,
//! recoloring or dragging (`saved`). `doc.agents` is the display order. Ids are the normalized
//! folder path ([`norm_folder`]).

use std::collections::{HashMap, HashSet};

use serde_json::Value as Json;

/// The storage key the doc lives under (`AGENTS_KEY`).
pub(crate) const AGENTS_KEY: &str = "lucid.agents.v1";
/// The storage key of the rail view (`VIEW_KEY`).
pub(crate) const VIEW_KEY: &str = "lucid.rail.view";
/// Longest Agent name, in UTF-16 units (`NAME_MAX`).
pub(crate) const NAME_MAX: usize = 48;
/// `WORKTREES_DIR_SUFFIX` in `queue_model.ts`.
const WORKTREES_DIR_SUFFIX: &str = ".lucid-worktrees";

/// A mascot palette (`ThemeKey`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Theme {
    /// The brand green.
    Lucid,
    /// Orange.
    Ember,
    /// Ice blue.
    Glacier,
    /// Purple.
    Orchid,
    /// Yellow.
    Solar,
    /// Grey green.
    Stealth,
}

impl Theme {
    /// `THEME_KEYS`, in order.
    pub(crate) const ALL: [Self; 6] = [
        Self::Lucid,
        Self::Ember,
        Self::Glacier,
        Self::Orchid,
        Self::Solar,
        Self::Stealth,
    ];

    /// The stored key.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Lucid => "lucid",
            Self::Ember => "ember",
            Self::Glacier => "glacier",
            Self::Orchid => "orchid",
            Self::Solar => "solar",
            Self::Stealth => "stealth",
        }
    }

    fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.key() == k)
    }
}

/// What an Agent is for (`AgentPurpose`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Builds an application.
    App,
    /// Analyzes documents.
    Docs,
    /// Research or data analysis.
    Analysis,
    /// Anything else.
    Other,
}

impl Purpose {
    /// `AGENT_PURPOSES`, in order.
    pub(crate) const ALL: [Self; 4] = [Self::App, Self::Docs, Self::Analysis, Self::Other];

    /// The stored key.
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Docs => "docs",
            Self::Analysis => "analysis",
            Self::Other => "other",
        }
    }

    /// The add flow's choice label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::App => "Build or develop an application",
            Self::Docs => "Analyze documents",
            Self::Analysis => "Research or data analysis",
            Self::Other => "Something else",
        }
    }

    /// The module header's purpose line.
    pub(crate) fn line(self) -> &'static str {
        match self {
            Self::App => "Builds an application",
            Self::Docs => "Analyzes documents",
            Self::Analysis => "Researches and analyzes data",
            Self::Other => "General work",
        }
    }

    fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == k)
    }
}

/// One Agent (`AgentRecord`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentRecord {
    /// [`norm_folder`] of `path`.
    pub(crate) id: String,
    /// The folder as first seen.
    pub(crate) path: String,
    /// The user's name; `None` is the auto name.
    pub(crate) name: Option<String>,
    /// A mascot palette, or `None` for the custom `hue`.
    pub(crate) theme: Option<Theme>,
    /// Custom hue, 0 to 359.
    pub(crate) hue: u16,
    /// Stays on the rail when it leaves every source.
    pub(crate) saved: bool,
    /// What it is for, when the user said.
    pub(crate) purpose: Option<Purpose>,
}

/// The stored list (`AgentsDoc`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AgentsDoc {
    /// Display order.
    pub(crate) agents: Vec<AgentRecord>,
    /// Removed folder ids: never re-added automatically.
    pub(crate) hidden: Vec<String>,
    /// The user ordered the list by hand.
    pub(crate) manual: bool,
    /// Main's folder id at the last merge.
    pub(crate) main: Option<String>,
}

/// Where Agents come from (`Sources`).
#[derive(Debug, Clone, Default)]
pub(crate) struct Sources<'a> {
    /// Main's folder.
    pub(crate) main: Option<&'a str>,
    /// Recent workspaces, newest first.
    pub(crate) recent: &'a [String],
    /// Live lanes' folders, any form.
    pub(crate) lanes: &'a [String],
}

/// The fields of a lane the rail reads (`LaneLike`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaneLike {
    /// Lane id.
    pub(crate) id: String,
    /// Its folder.
    pub(crate) cwd: String,
    /// Its status.
    pub(crate) status: String,
    /// Turns so far.
    pub(crate) turns: u64,
}

/// `trim()`: JS also trims the BOM.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// The first `n` UTF-16 units of `s` (`slice(0, n)`). Deliberate: a pair split at the cap is
/// dropped whole instead of leaving a lone surrogate.
fn clip_utf16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, ch) in s.char_indices() {
        units += ch.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// Folds separators, drops a trailing slash and lowercases (`normFolder`).
pub(crate) fn norm_folder(p: &str) -> String {
    let mut s = String::with_capacity(p.len());
    for ch in js_trim(p).chars() {
        if ch == '/' || ch == '\\' {
            if !s.ends_with('/') {
                s.push('/');
            }
        } else {
            s.push(ch);
        }
    }
    if s.chars().count() > 1 && s.ends_with('/') {
        s.pop();
    }
    s.to_lowercase()
}

/// The folder's last segment (`baseName`); the path itself when it has none.
pub(crate) fn base_name(path: &str) -> &str {
    path.split(['/', '\\'])
        .rfind(|s| !s.is_empty())
        .unwrap_or(path)
}

/// The main checkout a LUCID worktree branched from (`mainCheckoutCwd`).
pub(crate) fn main_checkout_cwd(cwd: &str) -> String {
    let sep = if cwd.contains('\\') { "\\" } else { "/" };
    let mut parts: Vec<String> = cwd.split(['/', '\\']).map(str::to_owned).collect();
    loop {
        let k = (0..parts.len().saturating_sub(1)).rev().find(|&i| {
            let seg = &parts[i];
            seg.len() > WORKTREES_DIR_SUFFIX.len()
                && seg.to_lowercase().ends_with(WORKTREES_DIR_SUFFIX)
                && !parts[i + 1].is_empty()
        });
        let Some(k) = k else {
            return parts.join(sep);
        };
        let head = parts[k][..parts[k].len() - WORKTREES_DIR_SUFFIX.len()].to_owned();
        parts.splice(k..k + 2, [head]);
    }
}

/// A stable palette per folder (`defaultTheme`, FNV-1a over UTF-16 units).
pub(crate) fn default_theme(id: &str) -> Theme {
    let mut h: u32 = 2_166_136_261;
    for u in id.encode_utf16() {
        h ^= u32::from(u);
        h = h.wrapping_mul(16_777_619);
    }
    let i = usize::try_from(h % 6).unwrap_or(0);
    Theme::ALL[i]
}

fn auto_record(path: &str) -> AgentRecord {
    let id = norm_folder(path);
    AgentRecord {
        theme: Some(default_theme(&id)),
        id,
        path: path.to_owned(),
        name: None,
        hue: 145,
        saved: false,
        purpose: None,
    }
}

/// `Number(v)` for a JSON value.
fn js_number(v: Option<&Json>) -> f64 {
    match v {
        Some(Json::Null) => 0.0,
        Some(Json::Bool(b)) => f64::from(u8::from(*b)),
        Some(Json::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Json::String(s)) => {
            let t = js_trim(s);
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        _ => f64::NAN,
    }
}

/// `clampHue`: rounded, wrapped into 0..360; anything not a number is 145.
pub(crate) fn clamp_hue(h: f64) -> u16 {
    let n = (h + 0.5).floor();
    if !n.is_finite() {
        return 145;
    }
    let w = n.rem_euclid(360.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "w is a whole number in 0..360"
    )]
    let out = w as u16;
    out
}

fn truthy(v: Option<&Json>) -> bool {
    match v {
        None | Some(Json::Null) => false,
        Some(Json::Bool(b)) => *b,
        Some(Json::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Json::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Parses the stored doc; anything malformed is an empty doc (`loadDoc`).
pub(crate) fn load_doc(raw: Option<&str>) -> AgentsDoc {
    let Some(j) = raw
        .filter(|r| !r.is_empty())
        .and_then(|r| serde_json::from_str::<Json>(r).ok())
    else {
        return AgentsDoc::default();
    };
    if !j.is_object() || j.get("v").and_then(Json::as_f64) != Some(1.0) {
        return AgentsDoc::default();
    }
    let mut seen = HashSet::new();
    let mut agents = Vec::new();
    for a in j
        .get("agents")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let Some(path) = a.get("path").and_then(Json::as_str) else {
            continue;
        };
        if !a.is_object() || js_trim(path).is_empty() {
            continue;
        }
        let id = norm_folder(path);
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = a
            .get("name")
            .and_then(Json::as_str)
            .map(js_trim)
            .filter(|n| !n.is_empty())
            .map(|n| clip_utf16(n, NAME_MAX).to_owned());
        agents.push(AgentRecord {
            id,
            path: path.to_owned(),
            name,
            theme: a
                .get("theme")
                .and_then(Json::as_str)
                .and_then(Theme::from_key),
            hue: clamp_hue(js_number(a.get("hue"))),
            saved: truthy(a.get("saved")),
            purpose: a
                .get("purpose")
                .and_then(Json::as_str)
                .and_then(Purpose::from_key),
        });
    }
    let mut hidden: Vec<String> = Vec::new();
    for h in j
        .get("hidden")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(h) = h.as_str().map(norm_folder)
            && !hidden.contains(&h)
        {
            hidden.push(h);
        }
    }
    AgentsDoc {
        agents,
        hidden,
        manual: truthy(j.get("manual")),
        main: j.get("main").and_then(Json::as_str).map(str::to_owned),
    }
}

fn js_str(s: &str) -> String {
    Json::from(s).to_string()
}

/// The stored form, in the TS key order (`saveDoc`).
pub(crate) fn save_doc(doc: &AgentsDoc) -> String {
    let agents: Vec<String> = doc
        .agents
        .iter()
        .map(|a| {
            let purpose = a
                .purpose
                .map(|p| format!(",\"purpose\":{}", js_str(p.key())))
                .unwrap_or_default();
            format!(
                "{{\"id\":{},\"path\":{},\"name\":{},\"theme\":{},\"hue\":{},\"saved\":{}{purpose}}}",
                js_str(&a.id),
                js_str(&a.path),
                a.name.as_deref().map_or_else(|| "null".to_owned(), js_str),
                a.theme.map_or_else(|| "null".to_owned(), |t| js_str(t.key())),
                a.hue,
                a.saved,
            )
        })
        .collect();
    let hidden: Vec<String> = doc.hidden.iter().map(|h| js_str(h)).collect();
    format!(
        "{{\"v\":1,\"agents\":[{}],\"hidden\":[{}],\"manual\":{},\"main\":{}}}",
        agents.join(","),
        hidden.join(","),
        doc.manual,
        doc.main
            .as_deref()
            .map_or_else(|| "null".to_owned(), js_str),
    )
}

/// Every source folder once, Main first, then recents, then lanes (`sourceFolders`).
pub(crate) fn source_folders(s: &Sources<'_>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut push = |p: &str| {
        if js_trim(p).is_empty() {
            return;
        }
        let id = norm_folder(p);
        if out.iter().all(|(i, _)| *i != id) {
            out.push((id, p.to_owned()));
        }
    };
    if let Some(m) = s.main {
        push(m);
    }
    for r in s.recent {
        push(r);
    }
    for l in s.lanes {
        push(&main_checkout_cwd(l));
    }
    out
}

/// Folds the sources into the doc (`mergeSources`).
pub(crate) fn merge_sources(doc: &AgentsDoc, s: &Sources<'_>) -> AgentsDoc {
    let folders: Vec<(String, String)> = source_folders(s)
        .into_iter()
        .filter(|(id, _)| !doc.hidden.contains(id))
        .collect();
    let present: HashSet<&str> = folders.iter().map(|(id, _)| id.as_str()).collect();
    let keep: Vec<&AgentRecord> = doc
        .agents
        .iter()
        .filter(|a| a.saved || present.contains(a.id.as_str()))
        .collect();
    let known: HashSet<&str> = keep.iter().map(|a| a.id.as_str()).collect();
    let mut agents: Vec<AgentRecord> = folders
        .iter()
        .filter(|(id, _)| !known.contains(id.as_str()))
        .map(|(_, p)| auto_record(p))
        .chain(keep.into_iter().cloned())
        .collect();
    let main_id = s.main.filter(|m| !m.is_empty()).map(norm_folder);
    if let (false, Some(m), Some(old)) = (doc.manual, &main_id, &doc.main)
        && m != old
        && let Some(i) = agents.iter().position(|a| a.id == *m)
        && i > 0
    {
        let a = agents.remove(i);
        agents.insert(0, a);
    }
    AgentsDoc {
        agents,
        hidden: doc.hidden.clone(),
        manual: doc.manual,
        main: main_id.or_else(|| doc.main.clone()),
    }
}

/// "+ Add agent": adds or brings back `path` at the top (`addAgent`).
pub(crate) fn add_agent(
    doc: &AgentsDoc,
    path: &str,
    name: Option<&str>,
    purpose: Option<Purpose>,
) -> AgentsDoc {
    let id = norm_folder(path);
    if id.is_empty() {
        return doc.clone();
    }
    let mut rec = doc
        .agents
        .iter()
        .find(|a| a.id == id)
        .cloned()
        .unwrap_or_else(|| auto_record(path));
    rec.saved = true;
    if let Some(n) = name
        .map(|n| clip_utf16(js_trim(n), NAME_MAX))
        .filter(|n| !n.is_empty())
    {
        rec.name = Some(n.to_owned());
    }
    if purpose.is_some() {
        rec.purpose = purpose;
    }
    let mut agents = vec![rec];
    agents.extend(doc.agents.iter().filter(|a| a.id != id).cloned());
    AgentsDoc {
        agents,
        hidden: doc.hidden.iter().filter(|h| **h != id).cloned().collect(),
        ..doc.clone()
    }
}

/// How a folder change carries an Agent (`FolderMode`).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the Change folder form (FLEET-332..339) is not ported yet"
    )
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Relocate {
    /// Point at another folder.
    Point,
    /// Copy the folder.
    Copy,
    /// Move the folder.
    Move,
}

/// The Agent `id` now lives in `path` (`relocateAgent`).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the Change folder form (FLEET-332..339) is not ported yet"
    )
)]
pub(crate) fn relocate_agent(doc: &AgentsDoc, id: &str, path: &str, mode: Relocate) -> AgentsDoc {
    let to = norm_folder(path);
    let Some(a) = doc.agents.iter().find(|a| a.id == id) else {
        return doc.clone();
    };
    if to.is_empty() || to == id {
        return doc.clone();
    }
    let others: Vec<&AgentRecord> = doc.agents.iter().filter(|x| x.id != to).collect();
    let mut hidden: Vec<String> = doc.hidden.iter().filter(|h| **h != to).cloned().collect();
    if mode == Relocate::Copy {
        let at = others.iter().position(|x| x.id == id).map_or(0, |i| i + 1);
        let copy = AgentRecord {
            id: to,
            path: path.to_owned(),
            name: a
                .name
                .as_ref()
                .map(|n| clip_utf16(&format!("{n} copy"), NAME_MAX).to_owned()),
            saved: true,
            ..a.clone()
        };
        let mut agents: Vec<AgentRecord> = others.into_iter().cloned().collect();
        agents.insert(at, copy);
        return AgentsDoc {
            agents,
            hidden,
            ..doc.clone()
        };
    }
    let moved = AgentRecord {
        id: to.clone(),
        path: path.to_owned(),
        saved: true,
        ..a.clone()
    };
    if !hidden.iter().any(|h| h == id) {
        hidden.push(id.to_owned());
    }
    AgentsDoc {
        agents: others
            .into_iter()
            .map(|x| if x.id == id { moved.clone() } else { x.clone() })
            .collect(),
        hidden,
        manual: doc.manual,
        main: if doc.main.as_deref() == Some(id) {
            Some(to)
        } else {
            doc.main.clone()
        },
    }
}

/// What Undo needs (`RemovedAgent`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemovedAgent {
    /// The record as it was.
    pub(crate) record: AgentRecord,
    /// Its place.
    pub(crate) index: usize,
    /// It was already hidden.
    pub(crate) was_hidden: bool,
}

/// Removes `id` and hides it (`removeAgent`).
pub(crate) fn remove_agent(doc: &AgentsDoc, id: &str) -> (AgentsDoc, Option<RemovedAgent>) {
    let Some(index) = doc.agents.iter().position(|a| a.id == id) else {
        return (doc.clone(), None);
    };
    let was_hidden = doc.hidden.iter().any(|h| h == id);
    let mut next = doc.clone();
    let record = next.agents.remove(index);
    if !was_hidden {
        next.hidden.push(id.to_owned());
    }
    (
        next,
        Some(RemovedAgent {
            record,
            index,
            was_hidden,
        }),
    )
}

/// Undo: the record back at its place, un-hidden (`restoreAgent`).
pub(crate) fn restore_agent(doc: &AgentsDoc, r: &RemovedAgent) -> AgentsDoc {
    let mut next = doc.clone();
    if !r.was_hidden {
        next.hidden.retain(|h| *h != r.record.id);
    }
    if !next.agents.iter().any(|a| a.id == r.record.id) {
        let at = r.index.min(next.agents.len());
        next.agents.insert(at, r.record.clone());
    }
    next
}

fn patch(doc: &AgentsDoc, id: &str, f: impl Fn(&mut AgentRecord)) -> AgentsDoc {
    let mut next = doc.clone();
    if let Some(a) = next.agents.iter_mut().find(|a| a.id == id) {
        f(a);
    }
    next
}

/// Rename; blank goes back to the auto name (`renameAgent`).
pub(crate) fn rename_agent(doc: &AgentsDoc, id: &str, name: &str) -> AgentsDoc {
    let v = clip_utf16(js_trim(name), NAME_MAX);
    patch(doc, id, |a| {
        a.name = (!v.is_empty()).then(|| v.to_owned());
        a.saved = true;
    })
}

/// A new color (`AgentColor`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AgentColor {
    /// A preset.
    Theme(Theme),
    /// A custom hue.
    Hue(f64),
}

/// Recolor (`recolorAgent`).
pub(crate) fn recolor_agent(doc: &AgentsDoc, id: &str, c: AgentColor) -> AgentsDoc {
    patch(doc, id, |a| {
        match c {
            AgentColor::Theme(t) => a.theme = Some(t),
            AgentColor::Hue(h) => {
                a.theme = None;
                a.hue = clamp_hue(h);
            }
        }
        a.saved = true;
    })
}

/// Moves `id` to `to` of the final list; the order becomes manual (`moveAgent`).
pub(crate) fn move_agent(doc: &AgentsDoc, id: &str, to: isize) -> AgentsDoc {
    let Some(from) = doc.agents.iter().position(|a| a.id == id) else {
        return doc.clone();
    };
    let mut next = doc.clone();
    let mut a = next.agents.remove(from);
    a.saved = true;
    let at = usize::try_from(to.max(0))
        .unwrap_or(0)
        .min(next.agents.len());
    next.agents.insert(at, a);
    next.manual = true;
    next
}

/// The label per Agent id (`displayNames`).
pub(crate) fn display_names(agents: &[AgentRecord]) -> HashMap<String, String> {
    let segs: HashMap<&str, Vec<&str>> = agents
        .iter()
        .map(|a| {
            let s = a
                .path
                .split(['/', '\\'])
                .filter(|s| !s.is_empty())
                .collect();
            (a.id.as_str(), s)
        })
        .collect();
    let label = |id: &str, depth: usize| -> String {
        let p = segs.get(id).map(Vec::as_slice).unwrap_or_default();
        let tail = p[p.len().saturating_sub(depth)..].join("/");
        if tail.is_empty() { p.join("/") } else { tail }
    };
    let auto: Vec<&AgentRecord> = agents.iter().filter(|a| a.name.is_none()).collect();
    let mut depth: HashMap<&str, usize> = auto.iter().map(|a| (a.id.as_str(), 1)).collect();
    for _ in 0..8 {
        let mut groups: Vec<(String, Vec<&str>)> = Vec::new();
        for a in &auto {
            let k = label(&a.id, depth[a.id.as_str()]).to_lowercase();
            match groups.iter_mut().find(|(g, _)| *g == k) {
                Some((_, ids)) => ids.push(&a.id),
                None => groups.push((k, vec![&a.id])),
            }
        }
        let mut changed = false;
        for (_, ids) in groups.iter().filter(|(_, ids)| ids.len() > 1) {
            for id in ids {
                let d = depth[id];
                if d < segs.get(id).map_or(0, Vec::len) {
                    depth.insert(id, d + 1);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    agents
        .iter()
        .map(|a| {
            let n = a.name.clone().unwrap_or_else(|| {
                let l = label(&a.id, depth.get(a.id.as_str()).copied().unwrap_or(1));
                if l.is_empty() { a.path.clone() } else { l }
            });
            (a.id.clone(), n)
        })
        .collect()
}

/// `isLaneBusy`.
pub(crate) fn is_lane_busy(status: &str) -> bool {
    status == "working" || status == "needs-approval"
}

/// A lane's own folder and its main checkout (`laneFolderIds`).
pub(crate) fn lane_folder_ids(cwd: &str) -> Vec<String> {
    let a = norm_folder(cwd);
    let b = norm_folder(&main_checkout_cwd(cwd));
    if a == b { vec![a] } else { vec![a, b] }
}

/// Live lanes' main checkouts (`laneSourceFolders`).
pub(crate) fn lane_source_folders(lanes: &[LaneLike]) -> Vec<String> {
    lanes
        .iter()
        .filter(|l| l.status != "stopped" && !l.cwd.is_empty())
        .map(|l| main_checkout_cwd(&l.cwd))
        .collect()
}

/// Folder ids with an agent working now (`workingFolders`). `main_busy_in` is Main's folder
/// while Main is mid-turn.
pub(crate) fn working_folders(main_busy_in: Option<&str>, lanes: &[LaneLike]) -> HashSet<String> {
    let mut out = HashSet::new();
    if let Some(m) = main_busy_in.filter(|m| !m.is_empty()) {
        out.insert(norm_folder(m));
    }
    for l in lanes {
        if is_lane_busy(&l.status) && !l.cwd.is_empty() {
            out.extend(lane_folder_ids(&l.cwd));
        }
    }
    out
}

/// One lane at the last poll (`LaneMemo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LaneMemo {
    busy: bool,
    turns: u64,
    folders: Vec<String>,
}

/// Folders whose lane turn ended since `prev` (`laneTurnEnds`). The first poll reports none.
pub(crate) fn lane_turn_ends(
    prev: Option<&HashMap<String, LaneMemo>>,
    lanes: &[LaneLike],
) -> (Vec<String>, HashMap<String, LaneMemo>) {
    let mut next = HashMap::new();
    let mut ended: Vec<String> = Vec::new();
    for l in lanes {
        let memo = LaneMemo {
            busy: is_lane_busy(&l.status),
            turns: l.turns,
            folders: if l.cwd.is_empty() {
                Vec::new()
            } else {
                lane_folder_ids(&l.cwd)
            },
        };
        if let Some(p) = prev.and_then(|p| p.get(&l.id))
            && ((p.busy && !memo.busy) || memo.turns > p.turns)
        {
            for f in &memo.folders {
                if !ended.contains(f) {
                    ended.push(f.clone());
                }
            }
        }
        next.insert(l.id.clone(), memo);
    }
    (ended, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src<'a>(main: Option<&'a str>, recent: &'a [String], lanes: &'a [String]) -> Sources<'a> {
        Sources {
            main,
            recent,
            lanes,
        }
    }
    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }
    fn ids(d: &AgentsDoc) -> Vec<&str> {
        d.agents.iter().map(|a| a.id.as_str()).collect()
    }
    fn lane(id: &str, cwd: &str, status: &str, turns: u64) -> LaneLike {
        LaneLike {
            id: id.into(),
            cwd: cwd.into(),
            status: status.into(),
            turns,
        }
    }
    fn merge(d: &AgentsDoc, main: &str, recent: &[&str]) -> AgentsDoc {
        merge_sources(d, &src(Some(main), &v(recent), &[]))
    }

    #[test]
    fn norm_and_base() {
        assert_eq!(norm_folder("C:\\Work\\Api\\"), "c:/work/api");
        assert_eq!(norm_folder("c:/work//api"), "c:/work/api");
        assert_eq!(norm_folder("/home/u/repo/"), "/home/u/repo");
        assert_eq!(norm_folder("/"), "/");
        assert_eq!(base_name("C:\\work\\api-gateway"), "api-gateway");
        assert_eq!(base_name("/home/u/repo/"), "repo");
        assert_eq!(base_name("C:\\"), "C:");
    }

    #[test]
    fn merge_first_list_and_worktrees() {
        let d = merge_sources(
            &AgentsDoc::default(),
            &src(
                Some("C:\\w\\main"),
                &v(&["C:\\w\\a", "c:/w/main", "C:\\w\\b"]),
                &v(&["C:\\w\\lane"]),
            ),
        );
        assert_eq!(ids(&d), ["c:/w/main", "c:/w/a", "c:/w/b", "c:/w/lane"]);
        assert!(d.agents.iter().all(|a| !a.saved && a.name.is_none()));
        assert_eq!(d.main.as_deref(), Some("c:/w/main"));
        let w = merge_sources(
            &AgentsDoc::default(),
            &src(None, &[], &v(&["C:\\w\\repo.lucid-worktrees\\api-1a2b"])),
        );
        assert_eq!(ids(&w), ["c:/w/repo"]);
    }

    #[test]
    fn merge_new_top_auto_leave_saved_stay() {
        let mut d = merge(&AgentsDoc::default(), "/w/a", &["/w/b", "/w/c"]);
        d = rename_agent(&d, "/w/c", "Client");
        d = merge(&d, "/w/a", &["/w/new"]);
        assert_eq!(ids(&d), ["/w/new", "/w/a", "/w/c"]);
        assert!(d.agents[2].saved);
    }

    #[test]
    fn merge_lifts_main_until_manual() {
        let mut d = merge(&AgentsDoc::default(), "/w/a", &["/w/b", "/w/c"]);
        d = merge(&d, "/w/c", &["/w/a", "/w/b"]);
        assert_eq!(ids(&d), ["/w/c", "/w/a", "/w/b"]);
        d = move_agent(&d, "/w/b", 0);
        assert_eq!(ids(&d), ["/w/b", "/w/c", "/w/a"]);
        d = merge(&d, "/w/a", &["/w/b", "/w/c"]);
        assert_eq!(ids(&d), ["/w/b", "/w/c", "/w/a"]);
        d = merge(&d, "/w/a", &["/w/b", "/w/c", "/w/fresh"]);
        assert_eq!(ids(&d)[0], "/w/fresh");
    }

    #[test]
    fn merge_is_stable_and_keeps_path_text() {
        let s = src(Some("/w/a"), &[], &[]);
        let r = v(&["/w/b"]);
        let l = v(&["/w/c"]);
        let s = Sources {
            recent: &r,
            lanes: &l,
            ..s
        };
        let once = merge_sources(&AgentsDoc::default(), &s);
        assert_eq!(save_doc(&merge_sources(&once, &s)), save_doc(&once));
        let f = source_folders(&src(Some("C:\\Work\\API"), &[], &[]));
        assert_eq!(f[0].1, "C:\\Work\\API");
    }

    #[test]
    fn remove_hide_add_undo() {
        let d = merge(&AgentsDoc::default(), "/w/a", &["/w/b"]);
        let (rd, r) = remove_agent(&d, "/w/b");
        assert_eq!(r.as_ref().map(|r| r.index), Some(1));
        let mut d2 = merge(&rd, "/w/a", &["/w/b"]);
        assert_eq!(ids(&d2), ["/w/a"]);
        d2 = add_agent(&d2, "/w/b", None, None);
        assert_eq!(ids(&d2), ["/w/b", "/w/a"]);
        assert_eq!(d2.hidden.len(), 0);
        assert!(d2.agents[0].saved);

        let mut d = merge(&AgentsDoc::default(), "/w/a", &["/w/b", "/w/c"]);
        d = recolor_agent(&d, "/w/b", AgentColor::Hue(200.0));
        let (rd, r) = remove_agent(&d, "/w/b");
        let back = restore_agent(&rd, &r.expect("removed"));
        assert_eq!(ids(&back), ["/w/a", "/w/b", "/w/c"]);
        assert_eq!(back.agents[1], d.agents[1]);
        assert_eq!(back.hidden.len(), 0);
        let (same, none) = remove_agent(&d, "/nope");
        assert_eq!((same, none), (d, None));
    }

    #[test]
    fn rename_recolor_move() {
        let mut d = merge(&AgentsDoc::default(), "/w/a", &[]);
        d = rename_agent(&d, "/w/a", &format!("  {}  ", "x".repeat(80)));
        assert_eq!(d.agents[0].name.as_ref().map(String::len), Some(NAME_MAX));
        assert!(d.agents[0].saved);
        d = rename_agent(&d, "/w/a", "   ");
        assert_eq!(d.agents[0].name, None);
        assert_eq!(display_names(&d.agents)["/w/a"], "a");
        d = recolor_agent(&d, "/w/a", AgentColor::Theme(Theme::Ember));
        assert_eq!(d.agents[0].theme, Some(Theme::Ember));
        d = recolor_agent(&d, "/w/a", AgentColor::Hue(725.0));
        assert_eq!((d.agents[0].theme, d.agents[0].hue), (None, 5));

        let mut d = merge(&AgentsDoc::default(), "/w/a", &["/w/b", "/w/c", "/w/d"]);
        d = move_agent(&d, "/w/a", 2);
        assert_eq!(ids(&d), ["/w/b", "/w/c", "/w/a", "/w/d"]);
        assert!(d.manual && d.agents[2].saved);
        d = move_agent(&d, "/w/d", -5);
        assert_eq!(ids(&d)[0], "/w/d");
        d = move_agent(&d, "/w/d", 99);
        assert_eq!(ids(&d)[3], "/w/d");
        let back = load_doc(Some(&save_doc(&d)));
        assert_eq!(ids(&back), ids(&d));
        assert!(back.manual);
    }

    #[test]
    fn display_names_dedupe() {
        let rec = |id: &str, path: &str, name: Option<&str>| {
            AgentRecord {
                name: name.map(str::to_owned),
                ..auto_record(path)
            }
            .with_id(id)
        };
        let n = display_names(&[
            rec("1", "C:\\work\\api", None),
            rec("2", "C:\\games\\api", None),
            rec("3", "/x/one/svc/web", None),
            rec("4", "/x/two/svc/web", None),
            rec("5", "/solo/tool", None),
        ]);
        assert_eq!(
            ["1", "2", "3", "4", "5"].map(|k| n[k].as_str()),
            [
                "work/api",
                "games/api",
                "one/svc/web",
                "two/svc/web",
                "tool"
            ]
        );
        let n = display_names(&[
            rec("1", "/a/api", Some("Gateway")),
            rec("2", "/b/api", None),
        ]);
        assert_eq!((n["1"].as_str(), n["2"].as_str()), ("Gateway", "api"));
        let n = display_names(&[rec("1", "/a/API", None), rec("2", "/b/api", None)]);
        assert_eq!(n["1"], "a/API");
    }

    impl AgentRecord {
        fn with_id(mut self, id: &str) -> Self {
            id.clone_into(&mut self.id);
            self
        }
    }

    #[test]
    fn load_doc_never_fails() {
        assert_eq!(load_doc(None), AgentsDoc::default());
        assert_eq!(load_doc(Some("{oops")), AgentsDoc::default());
        assert_eq!(
            load_doc(Some(r#"{"v":2,"agents":[]}"#)),
            AgentsDoc::default()
        );
        let d = load_doc(Some(
            r#"{"v":1,"manual":true,"hidden":["C:\\X",5],"agents":[{"path":"C:\\w\\a","theme":"bogus","hue":"x","saved":1,"name":"  A  "},{"path":"c:/w/a/"},{"nope":true},null]}"#,
        ));
        assert_eq!(ids(&d), ["c:/w/a"]);
        let a = &d.agents[0];
        assert_eq!(
            (a.theme, a.hue, a.saved, a.name.as_deref(), a.path.as_str()),
            (None, 145, true, Some("A"), "C:\\w\\a")
        );
        assert_eq!(d.hidden, ["c:/x"]);
        assert_eq!(default_theme("/w/a"), default_theme("/w/a"));
    }

    #[test]
    fn working_and_turn_ends() {
        let w = working_folders(
            Some("C:\\w\\main"),
            &[
                lane("1", "C:\\w\\repo.lucid-worktrees\\x-1", "working", 0),
                lane("2", "C:\\w\\idle", "awaiting-input", 0),
                lane("3", "C:\\w\\ask", "needs-approval", 0),
            ],
        );
        let mut w: Vec<_> = w.into_iter().collect();
        w.sort();
        assert_eq!(
            w,
            [
                "c:/w/ask",
                "c:/w/main",
                "c:/w/repo",
                "c:/w/repo.lucid-worktrees/x-1"
            ]
        );
        assert_eq!(working_folders(None, &[]).len(), 0);
        assert_eq!(lane_folder_ids("/w/r"), ["/w/r"]);
        assert_eq!(
            lane_folder_ids("/w/r.lucid-worktrees/a-1"),
            ["/w/r.lucid-worktrees/a-1", "/w/r"]
        );
        assert_eq!(
            lane_source_folders(&[
                lane("1", "/w/a", "working", 0),
                lane("2", "/w/b", "stopped", 0),
                lane("3", "", "done", 0)
            ]),
            ["/w/a"]
        );
        let (e, n) = lane_turn_ends(None, &[lane("1", "/w/a", "working", 1)]);
        assert_eq!(e.len(), 0);
        let (e, n) = lane_turn_ends(Some(&n), &[lane("1", "/w/a", "awaiting-input", 1)]);
        assert_eq!(e, ["/w/a"]);
        let (e, n) = lane_turn_ends(Some(&n), &[lane("1", "/w/a", "awaiting-input", 2)]);
        assert_eq!(e, ["/w/a"]);
        let (e, n) = lane_turn_ends(Some(&n), &[lane("1", "/w/a", "awaiting-input", 2)]);
        assert_eq!(e.len(), 0);
        let (e, _) = lane_turn_ends(Some(&n), &[lane("9", "/w/z", "awaiting-input", 3)]);
        assert_eq!(e.len(), 0);
    }

    #[test]
    fn add_flow_name_and_purpose() {
        let d = add_agent(
            &AgentsDoc::default(),
            "C:\\Work\\Shop",
            Some("Storefront"),
            Some(Purpose::App),
        );
        let back = load_doc(Some(&save_doc(&d)));
        assert_eq!(back.agents[0].name.as_deref(), Some("Storefront"));
        assert_eq!(back.agents[0].purpose, Some(Purpose::App));
        let d = add_agent(
            &AgentsDoc::default(),
            "/w/docs",
            Some("  "),
            Some(Purpose::Docs),
        );
        assert_eq!(d.agents[0].name, None);
        let tampered = save_doc(&d).replace("\"docs\"", "\"rm -rf\"");
        assert_eq!(load_doc(Some(&tampered)).agents[0].purpose, None);
    }

    #[test]
    fn relocate_modes() {
        let start = || {
            let mut d = add_agent(&AgentsDoc::default(), "C:\\work\\other", None, None);
            d = add_agent(&d, "C:\\work\\app", Some("Shop"), Some(Purpose::App));
            d = recolor_agent(&d, "c:/work/app", AgentColor::Hue(200.0));
            add_agent(&d, "C:\\work\\top", None, None)
        };
        for mode in [Relocate::Point, Relocate::Move] {
            let d = relocate_agent(&start(), "c:/work/app", "D:\\agents\\shop", mode);
            assert_eq!(ids(&d), ["c:/work/top", "d:/agents/shop", "c:/work/other"]);
            let a = &d.agents[1];
            assert_eq!(
                (
                    a.path.as_str(),
                    a.name.as_deref(),
                    a.hue,
                    a.theme,
                    a.purpose,
                    a.saved
                ),
                (
                    "D:\\agents\\shop",
                    Some("Shop"),
                    200,
                    None,
                    Some(Purpose::App),
                    true
                )
            );
            assert!(d.hidden.iter().any(|h| h == "c:/work/app"));
            let m = merge_sources(&d, &src(None, &v(&["C:\\work\\app"]), &[]));
            assert!(!ids(&m).contains(&"c:/work/app"));
        }
        let d = relocate_agent(
            &start(),
            "c:/work/app",
            "D:\\agents\\shop-copy",
            Relocate::Copy,
        );
        assert_eq!(
            ids(&d),
            [
                "c:/work/top",
                "c:/work/app",
                "d:/agents/shop-copy",
                "c:/work/other"
            ]
        );
        assert_eq!(d.agents[2].name.as_deref(), Some("Shop copy"));
        assert_eq!(d.hidden.len(), 0);
        let (d, _) = remove_agent(&start(), "c:/work/other");
        let moved = relocate_agent(&d, "c:/work/app", "C:\\work\\other", Relocate::Move);
        assert_eq!(
            ids(&moved)
                .iter()
                .filter(|i| **i == "c:/work/other")
                .count(),
            1
        );
        assert!(!moved.hidden.iter().any(|h| h == "c:/work/other"));
        let s = start();
        assert_eq!(relocate_agent(&s, "nope", "D:\\x", Relocate::Move), s);
        assert_eq!(
            relocate_agent(&s, "c:/work/app", "c:/WORK/app/", Relocate::Move),
            s
        );
    }
}
