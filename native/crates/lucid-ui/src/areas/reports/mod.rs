// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engineering Reports (`openReportsPanel`, `openReportEntry` in app.ts): the panel that makes a brief
//! of the ticked repositories and lists every saved report, and the report viewer. The engine does the
//! work (`/api/brief`, `/api/report*`, `/api/eval/rollup`); nothing is asked while both are closed.

mod body;
mod list;
mod panel;
mod viewer;
mod wire;

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Rect, Ui, vec2};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value as Json, json};

use self::body::Body;
pub(crate) use self::body::{Outcome, Piece, chart, outcome, split_outcome};
pub(crate) use self::wire::Kind;
use self::wire::{Entry, Repo};
use crate::areas::{
    Area, AreaCtx, AreaId, DialogTicket, EngineCall, EngineError, FileDialog, FileDialogResult,
    FileFilter, FloatingDialog, ShellEvent,
};

/// The area of the panel.
pub fn area() -> Box<dyn Area> {
    Box::new(ReportsArea::default())
}

/// Show one saved report in the viewer (the chat's "Open in Reports" link).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenReport {
    /// The brief's file name in the store.
    pub rel: String,
    /// The viewer's heading.
    pub title: String,
}

const SORT_PREF: &str = "lucid.reportRepoSort";
const ROLES: [(&str, &str); 4] = [
    ("developer", "Developer"),
    ("security", "Security"),
    ("manager", "Manager"),
    ("executive", "Executive"),
];
const NOTEBOOK: &str = "https://notebooklm.google.com";

/// What the engine was asked for, or answered.
#[derive(Debug, Clone, Default, PartialEq)]
enum Loaded<T> {
    #[default]
    Loading,
    Failed,
    Ready(T),
}

/// Which report, and where it lives.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    kind: Kind,
    rel: String,
    title: String,
    archived: bool,
}

/// What a read report is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Want {
    View,
    Copy,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Archive,
    Restore,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Export {
    Poam,
    Ckl,
}

/// A save dialog waiting for its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Saving {
    Markdown,
    Export(Export, u64),
}

/// A generated brief as shown under the button.
#[derive(Debug)]
struct Preview {
    counts: Vec<(String, u64)>,
    body: Body,
}

struct Viewer {
    target: Target,
    markdown: String,
    body: Body,
}

/// A knowledge graph push waiting for the user to choose the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pick {
    target: Target,
    graphs: Vec<(&'static str, &'static str)>,
}

enum Msg {
    Role(Option<String>),
    Repos(u64, Option<(Vec<Repo>, bool)>),
    /// In which workspace ([`ReportsArea::workspace`]), and what the engine said.
    Added(u64, Option<Json>),
    Brief(Option<Json>),
    Rollup(Option<String>),
    Export(Export, Option<(String, String, u64)>),
    List(u64, Option<Vec<Entry>>),
    Read(Target, Want, Option<String>),
    Moved(Move, bool),
    Personal(Target, Option<Json>),
    Pushed(&'static str, Result<(), String>),
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of one panel"
)]
struct ReportsArea {
    inbox: Arc<Mutex<Vec<Msg>>>,
    /// The pass the panel was last drawn in: a gap means it was opened anew.
    drawn: Option<u64>,
    /// Counts the workspaces: the chosen repositories belong to one of them.
    workspace: u64,
    /// Numbers each load, so a late answer to an earlier one is dropped.
    seq: u64,
    repos_seq: u64,
    list_seq: u64,
    role: usize,
    role_chosen: bool,
    repos: Loaded<(Vec<Repo>, bool)>,
    checked: HashSet<String>,
    prs: HashSet<String>,
    by_name: bool,
    collapsed: bool,
    add: String,
    adding: bool,
    no_fetch: bool,
    /// 7, 14 or 30; 0 before the user chose.
    since: u32,
    generating: Option<usize>,
    preview: Option<Preview>,
    rolling: bool,
    exporting: [bool; 2],
    archived: bool,
    list: Loaded<Vec<Entry>>,
    viewer: Option<Viewer>,
    pick: Option<Pick>,
    saving: Vec<(DialogTicket, Saving)>,
    clip: Option<String>,
}

/// The fields hold repository links: none is shown.
impl fmt::Debug for ReportsArea {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReportsArea").finish_non_exhaustive()
    }
}

fn warn(title: &str, desc: impl Into<String>) -> ToastOpts {
    ToastOpts::new(title, desc.into())
        .tone(ToastTone::Warn)
        .timeout(3200.0)
}

fn done(title: &str, desc: impl Into<String>) -> ToastOpts {
    ToastOpts::new(title, desc.into()).timeout(2400.0)
}

fn copy(ui: &Ui, ctx: &AreaCtx<'_>, markdown: &str) {
    ui.ctx().copy_text(markdown.to_owned());
    ctx.toast(done("Copied", "Report markdown is on your clipboard."));
}

/// `reportFilename`.
fn file_name(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 60 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    format!("{}.md", if out.is_empty() { "report" } else { out })
}

/// `encodeURIComponent`.
fn encoded(s: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

impl ReportsArea {
    fn call(
        &self,
        ctx: &AreaCtx<'_>,
        call: EngineCall,
        read: impl FnOnce(Result<String, EngineError>) -> Msg + Send + 'static,
    ) {
        let inbox = Arc::clone(&self.inbox);
        ctx.engine().call(
            call,
            Box::new(move |reply| {
                let msg = read(reply);
                inbox
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(msg);
            }),
        );
    }

    /// The panel was opened: what the old app reads each time it builds it.
    fn open(&mut self, ctx: &AreaCtx<'_>) {
        self.by_name = ctx.prefs().get(SORT_PREF).as_deref() == Some("name");
        // Each opening picks anew: the workspace may have changed since.
        self.checked.clear();
        self.prs.clear();
        if !self.role_chosen {
            self.call(ctx, EngineCall::get("/api/settings"), |r| {
                Msg::Role(wire::data(r).and_then(|d| d["role"].as_str().map(str::to_owned)))
            });
        }
        self.load_repos(ctx);
        self.load_list(ctx);
    }

    fn load_repos(&mut self, ctx: &AreaCtx<'_>) {
        self.seq += 1;
        let seq = self.seq;
        self.repos_seq = seq;
        if !matches!(self.repos, Loaded::Ready(_)) {
            self.repos = Loaded::Loading;
        }
        self.call(ctx, EngineCall::get("/api/report/repos"), move |r| {
            Msg::Repos(seq, wire::data(r).and_then(|d| wire::repos(&d)))
        });
    }

    fn load_list(&mut self, ctx: &AreaCtx<'_>) {
        self.seq += 1;
        let seq = self.seq;
        self.list_seq = seq;
        self.list = Loaded::Loading;
        let path = if self.archived {
            "/api/reports?archived=1"
        } else {
            "/api/reports"
        };
        self.call(ctx, EngineCall::get(path), move |r| {
            Msg::List(seq, wire::data(r).and_then(|d| wire::entries(&d)))
        });
    }

    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "a plain on/off that the caller has as a bool"
    )]
    fn show_repos(&mut self, repos: Vec<Repo>, gh: bool) {
        // The first is the active workspace: a plain Generate includes it.
        if self.checked.is_empty() {
            self.checked.extend(repos.first().map(|r| r.path.clone()));
        }
        self.repos = Loaded::Ready((repos, gh));
    }

    fn add_repo(&mut self, ctx: &AreaCtx<'_>) {
        let value = self.add.trim();
        if value.is_empty() || self.adding {
            return;
        }
        let url = ["http://", "https://", "git@", "ssh://"]
            .iter()
            .any(|p| value.starts_with(p));
        let key = if url { "url" } else { "path" };
        let body = json!({ key: value }).to_string();
        self.adding = true;
        let workspace = self.workspace;
        self.call(
            ctx,
            EngineCall::post("/api/report/repos/add", body),
            move |r| {
                // A refusal carries the list and the reason in `data`.
                Msg::Added(workspace, wire::json(r).map(|mut v| v["data"].take()))
            },
        );
    }

    fn selection(&self) -> Vec<Json> {
        let Loaded::Ready((repos, gh)) = &self.repos else {
            return Vec::new();
        };
        repos
            .iter()
            .filter(|r| self.checked.contains(&r.path))
            .map(|r| {
                let prs = *gh && r.is_github && self.prs.contains(&r.path);
                json!({ "path": r.path, "fetch": !self.no_fetch, "prs": prs })
            })
            .collect()
    }

    fn generate(&mut self, ctx: &AreaCtx<'_>) {
        let repos = self.selection();
        let role = ROLES.get(self.role).map_or("developer", |r| r.0);
        let since = if self.since == 0 { 7 } else { self.since };
        self.collapsed = true;
        self.generating = Some(repos.len());
        let body = json!({ "role": role, "save": true, "repos": repos, "sinceDays": since });
        self.call(ctx, EngineCall::post("/api/brief", body.to_string()), |r| {
            Msg::Brief(wire::data(r).filter(|d| d["brief"].is_string()))
        });
    }

    fn rollup(&mut self, ctx: &AreaCtx<'_>) {
        self.rolling = true;
        self.call(ctx, EngineCall::post("/api/eval/rollup", "{}"), |r| {
            Msg::Rollup(wire::data(r).and_then(|d| {
                d["rel"]
                    .as_str()
                    .filter(|r| !r.is_empty())
                    .map(str::to_owned)
            }))
        });
    }

    fn export(&mut self, what: Export, ctx: &AreaCtx<'_>) {
        let (path, key, fallback) = match what {
            Export::Poam => ("/api/brief/poam", "csv", "poam.csv"),
            Export::Ckl => ("/api/brief/ckl", "ckl", "crosswalk.ckl"),
        };
        if let Some(busy) = self.exporting.get_mut(usize::from(what == Export::Ckl)) {
            *busy = true;
        }
        self.call(ctx, EngineCall::get(path), move |r| {
            Msg::Export(
                what,
                wire::data(r).and_then(|d| {
                    let text = d[key].as_str().filter(|t| !t.is_empty())?.to_owned();
                    let name = d["filename"].as_str().filter(|n| !n.is_empty());
                    Some((
                        text,
                        name.unwrap_or(fallback).to_owned(),
                        d["rows"].as_u64().unwrap_or_default(),
                    ))
                }),
            )
        });
    }

    fn read(&self, target: Target, want: Want, ctx: &AreaCtx<'_>) {
        let mut path = format!(
            "/api/report?kind={}&rel={}",
            target.kind.name(),
            encoded(&target.rel)
        );
        if target.archived {
            path.push_str("&archived=1");
        }
        self.call(ctx, EngineCall::get(path), move |r| {
            let text = wire::data(r).and_then(|d| d["markdown"].as_str().map(str::to_owned));
            Msg::Read(target, want, text)
        });
    }

    fn move_report(&self, what: Move, target: &Target, ctx: &AreaCtx<'_>) {
        let (path, key) = match what {
            Move::Archive => ("/api/report/archive", "archived"),
            Move::Restore => ("/api/report/restore", "restored"),
            Move::Delete => ("/api/report/delete", "deleted"),
        };
        let body = json!({ "kind": target.kind.name(), "rel": target.rel }).to_string();
        self.call(ctx, EngineCall::post(path, body), move |r| {
            let ok = wire::data(r).is_some_and(|d| d[key].as_bool() == Some(true));
            Msg::Moved(what, ok)
        });
    }

    fn push_to_graph(&mut self, target: Target, ctx: &AreaCtx<'_>) {
        self.pick = None;
        self.call(ctx, EngineCall::get("/api/personal"), move |r| {
            Msg::Personal(target, wire::data(r))
        });
    }

    fn push(&self, target: &Target, scope: &str, label: &'static str, ctx: &AreaCtx<'_>) {
        let body = json!({
            "kind": target.kind.name(),
            "rel": target.rel,
            "scope": scope,
            "archived": target.archived,
        });
        self.call(
            ctx,
            EngineCall::post("/api/report/to-kg", body.to_string()),
            move |r| {
                let v = wire::json(r).unwrap_or_default();
                let result = if v["ok"].as_bool() == Some(true) {
                    Ok(())
                } else {
                    let why = v["error"].as_str().or_else(|| v["data"]["error"].as_str());
                    Err(why
                        .unwrap_or("Could not write to the knowledge graph.")
                        .to_owned())
                };
                Msg::Pushed(label, result)
            },
        );
    }

    fn copy_waiting(&mut self, ui: &Ui, ctx: &AreaCtx<'_>) {
        if let Some(markdown) = self.clip.take() {
            copy(ui, ctx, &markdown);
        }
    }

    fn save(&mut self, name: String, text: String, kind: Saving, ctx: &AreaCtx<'_>) {
        let (title, filter) = match &kind {
            Saving::Markdown => ("Download report", FileFilter::new("Markdown", ["md"])),
            Saving::Export(Export::Poam, _) => ("Export POA&M", FileFilter::new("CSV", ["csv"])),
            Saving::Export(Export::Ckl, _) => (
                "Export STIG checklist",
                FileFilter::new("STIG Viewer", ["ckl"]),
            ),
        };
        let ticket = ctx.file_dialog(FileDialog::SaveText {
            title: title.to_owned(),
            default_name: name,
            filters: vec![filter],
            text,
        });
        self.saving.push((ticket, kind));
    }

    fn saved(&mut self, ctx: &AreaCtx<'_>) {
        self.saving.retain(|(ticket, kind)| {
            let Some(result) = ctx.dialog_result(*ticket) else {
                return true;
            };
            match (result, kind) {
                (FileDialogResult::Picked(_), Saving::Markdown) => {
                    ctx.toast(done("Saved", "The report was written."));
                }
                (FileDialogResult::Picked(_), Saving::Export(Export::Poam, rows)) => {
                    let s = if *rows == 1 { "" } else { "s" };
                    ctx.toast(
                        done(
                            "POA&M exported",
                            format!("{rows} control-mapped item{s}. Draft - validate the control/CCI mappings against your baseline before eMASS import."),
                        )
                        .timeout(5200.0),
                    );
                }
                (FileDialogResult::Picked(_), Saving::Export(Export::Ckl, rows)) => {
                    let s = if *rows == 1 { "" } else { "s" };
                    ctx.toast(
                        done(
                            "STIG checklist exported",
                            format!("{rows} item{s} as .ckl. Open in STIG Viewer. Draft - Vuln IDs are synthetic, keyed by CCI; validate before use."),
                        )
                        .timeout(5600.0),
                    );
                }
                (FileDialogResult::Failed(why), _) => ctx.toast(warn("Not saved", why)),
                (FileDialogResult::Cancelled | FileDialogResult::PickedMany(_), _) => {}
            }
            false
        });
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) {
        let landed =
            std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for msg in landed {
            self.landed(msg, ctx);
        }
    }

    fn landed(&mut self, msg: Msg, ctx: &AreaCtx<'_>) {
        match msg {
            Msg::Role(role) => {
                if let Some(i) = ROLES.iter().position(|r| Some(r.0) == role.as_deref())
                    && !self.role_chosen
                {
                    self.role = i;
                }
            }
            Msg::Repos(seq, reply) => {
                if seq != self.repos_seq {
                    return;
                }
                match reply {
                    Some((repos, gh)) => self.show_repos(repos, gh),
                    None => self.repos = Loaded::Failed,
                }
            }
            Msg::Added(workspace, data) => self.added(workspace, data.as_ref(), ctx),
            Msg::Brief(data) => self.brief(data.as_ref(), ctx),
            Msg::Rollup(rel) => self.rolled_up(rel, ctx),
            Msg::Export(what, reply) => self.exported(what, reply, ctx),
            Msg::List(seq, entries) => {
                if seq == self.list_seq {
                    self.list = entries.map_or(Loaded::Failed, Loaded::Ready);
                }
            }
            Msg::Read(target, want, markdown) => match (markdown, want) {
                (None, Want::View) => {
                    ctx.toast(warn("Could not open", "The report file wasn't found."));
                }
                (None, _) => ctx.toast(warn("Could not read", "The report file wasn't found.")),
                (Some(markdown), Want::View) => {
                    self.viewer = Some(Viewer {
                        body: Body::parse(&markdown),
                        markdown,
                        target,
                    });
                }
                // Put on the clipboard by the next drawing: that needs egui's context.
                (Some(markdown), Want::Copy) => self.clip = Some(markdown),
                (Some(markdown), Want::Download) => {
                    self.save(file_name(&target.title), markdown, Saving::Markdown, ctx);
                }
            },
            Msg::Moved(what, ok) => {
                ctx.toast(match (what, ok) {
                    (Move::Archive, true) => done(
                        "Archived",
                        "Moved to the archive. Delete again there to remove it for good.",
                    ),
                    (Move::Restore, true) => done("Restored", "Back in the active list."),
                    (Move::Delete, true) => done("Deleted", "Permanently removed."),
                    (Move::Archive, false) => warn("Not archived", "The report was not moved."),
                    (Move::Restore, false) => warn("Not restored", "The report was not moved."),
                    (Move::Delete, false) => warn(
                        "Not deleted",
                        "Only archived reports can be permanently deleted.",
                    ),
                });
                self.load_list(ctx);
            }
            Msg::Personal(target, status) => self.personal(target, status.as_ref(), ctx),
            Msg::Pushed(label, result) => ctx.toast(match result {
                Ok(()) => done(
                    "Pushed to the knowledge graph",
                    format!("Saved to your {label} as a report node."),
                ),
                Err(why) => warn("Not pushed", why),
            }),
        }
    }

    fn brief(&mut self, data: Option<&Json>, ctx: &AreaCtx<'_>) {
        self.generating = None;
        let Some(d) = data else {
            ctx.toast(warn(
                "Could not generate",
                "The local engine didn't return a brief.",
            ));
            return;
        };
        self.preview = Some(Preview {
            counts: wire::counts(&d["counts"]),
            body: Body::parse(d["brief"].as_str().unwrap_or_default()),
        });
        if d["savedRel"].as_str().is_none() {
            ctx.toast(warn(
                "Not saved",
                "The brief is shown here but could not be added to the list.",
            ));
        }
        self.load_list(ctx);
    }

    fn rolled_up(&mut self, rel: Option<String>, ctx: &AreaCtx<'_>) {
        self.rolling = false;
        let Some(rel) = rel else {
            ctx.toast(warn(
                "Couldn't build the rollup",
                "The Model-Evaluation ledger couldn't be read. Try again in a moment.",
            ));
            return;
        };
        self.load_list(ctx);
        let target = Target {
            kind: Kind::Brief,
            rel,
            title: "Model Evaluation Rollup".to_owned(),
            archived: false,
        };
        self.read(target, Want::View, ctx);
    }

    fn exported(&mut self, what: Export, reply: Option<(String, String, u64)>, ctx: &AreaCtx<'_>) {
        if let Some(busy) = self.exporting.get_mut(usize::from(what == Export::Ckl)) {
            *busy = false;
        }
        match reply {
            Some((text, name, rows)) => self.save(name, text, Saving::Export(what, rows), ctx),
            None => ctx.toast(warn(
                "Could not export",
                match what {
                    Export::Poam => "The POA&M generator returned nothing.",
                    Export::Ckl => "The checklist generator returned nothing.",
                },
            )),
        }
    }

    fn added(&mut self, workspace: u64, data: Option<&Json>, ctx: &AreaCtx<'_>) {
        self.adding = false;
        let listed = data.and_then(wire::repos);
        let refused = data
            .and_then(|d| d["error"].as_str())
            .filter(|e| !e.is_empty());
        let Some((repos, gh)) = listed else {
            ctx.toast(warn("Could not add repo", "Check the path or URL."));
            return;
        };
        if let Some(why) = refused {
            ctx.toast(warn("Could not add repo", wire::redacted(why)));
            return;
        }
        self.add.clear();
        if workspace != self.workspace {
            // The list is as it was before the change, and nothing of it is chosen here.
            self.load_repos(ctx);
            ctx.toast(done("Repo added", "It's now selectable for reports."));
            return;
        }
        let new = match &self.repos {
            Loaded::Ready((old, _)) => repos
                .iter()
                .find(|r| !old.iter().any(|o| o.path == r.path))
                .map(|r| r.path.clone()),
            _ => None,
        };
        // A list still on its way is older than this one.
        self.repos_seq = 0;
        self.show_repos(repos, gh);
        self.checked.extend(new);
        ctx.toast(done("Repo added", "It's now selectable for reports."));
    }

    fn personal(&mut self, target: Target, status: Option<&Json>, ctx: &AreaCtx<'_>) {
        let Some(st) = status else {
            ctx.toast(warn(
                "Not pushed",
                "The engine did not answer. Try again in a moment.",
            ));
            return;
        };
        if st["enabled"].as_bool() != Some(true) {
            ctx.toast(warn(
                "Personalization is off",
                "Turn it on in Settings \u{2192} Personalization to push reports to your knowledge graph.",
            ));
            return;
        }
        let mut graphs = Vec::new();
        if st["unlocked"].as_bool() == Some(true) {
            graphs.push(("work", "Work graph"));
            graphs.push(("personal", "Personal graph"));
        }
        if st["cuiUnlocked"].as_bool() == Some(true) {
            graphs.push(("cui", "CUI graph"));
        }
        match graphs.as_slice() {
            [] => ctx.toast(warn(
                "Knowledge graph locked",
                "Unlock a compartment in Settings \u{2192} Personalization first.",
            )),
            [(scope, label)] => self.push(&target, scope, label, ctx),
            _ => self.pick = Some(Pick { target, graphs }),
        }
    }
}

impl Area for ReportsArea {
    fn id(&self) -> AreaId {
        AreaId::Reports
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) {
        let pass = ui.ctx().cumulative_pass_nr();
        if self.drawn.is_none_or(|d| d + 2 < pass) {
            self.open(ctx);
        }
        self.drawn = Some(pass);
        self.copy_waiting(ui, ctx);
        self.panel(ui, ctx);
    }

    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
        if !self.saving.is_empty() {
            self.saved(ctx);
        }
    }

    fn on_event(&mut self, event: &ShellEvent, ctx: &AreaCtx<'_>) {
        if let Some(open) = event.get::<OpenReport>() {
            let target = Target {
                kind: Kind::Brief,
                rel: open.rel.clone(),
                title: open.title.clone(),
                archived: false,
            };
            self.read(target, Want::View, ctx);
        }
        if matches!(event, ShellEvent::WorkspaceOpened(_)) {
            // The old window builds the panel anew each time, so nothing chosen for one workspace reaches
            // the next. Here the panel lives on: a plain Generate would report on the workspace before.
            self.workspace += 1;
            self.checked.clear();
            self.prs.clear();
            self.repos = Loaded::default();
            self.repos_seq = 0;
            self.drawn = None;
        }
    }

    fn wants_float(&mut self, _ctx: &AreaCtx<'_>) -> bool {
        self.viewer.is_some()
    }

    fn floating_rect(&mut self, window: Rect, _ctx: &AreaCtx<'_>) -> Option<Rect> {
        self.viewer.as_ref()?;
        let size = vec2((window.width() * 0.95).min(860.0), window.height() * 0.9);
        Some(Rect::from_center_size(window.center(), size))
    }

    fn floating_dialog(&mut self) -> Option<FloatingDialog> {
        self.viewer.as_ref().map(|v| FloatingDialog {
            title: v.target.title.clone(),
            modal: true,
        })
    }

    fn floating_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>) -> bool {
        self.viewer_ui(ui, ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::areas::{NoEngine, Requests};

    fn repos(paths: [&str; 2]) -> Vec<Repo> {
        let repo = |path: &str| Repo {
            path: path.to_owned(),
            is_github: true,
            ..Repo::default()
        };
        paths.map(repo).into()
    }

    #[test]
    fn a_change_of_the_workspace_forgets_the_chosen_repositories() {
        let palette = lucid_ui_kit::theme::palette("lucid-dark").expect("theme");
        let (requests, engine) = (Requests::default(), NoEngine);
        let ctx = AreaCtx::new(palette, &requests, &engine);
        let chosen = |a: &ReportsArea| {
            let paths = a.selection().into_iter().map(|mut r| r["path"].take());
            paths.collect::<Vec<Json>>()
        };
        let mut area = ReportsArea::default();
        area.show_repos(repos(["/w/a", "/w/b"]), true);
        area.prs.insert("/w/a".into());
        assert_eq!(chosen(&area), ["/w/a"]);

        area.on_event(&ShellEvent::WorkspaceOpened("/w/b".into()), &ctx);
        assert_eq!(chosen(&area), Vec::<Json>::new());
        // The first workspace is among the recent ones, so it is listed again.
        area.show_repos(repos(["/w/b", "/w/a"]), true);
        assert_eq!(chosen(&area), ["/w/b"]);
        assert_eq!(area.prs, HashSet::new());

        // A repository that was still being added when the workspace changed: its list is the old one.
        let late = json!({ "ghAuth": true, "repos": [
            { "path": "/w/a", "name": "a", "isGit": true },
            { "path": "/w/new", "name": "new", "isGit": true },
        ] });
        area.landed(Msg::Added(0, Some(late)), &ctx);
        assert_eq!(area.checked, HashSet::from(["/w/b".to_owned()]));
    }

    #[test]
    fn a_title_makes_a_file_name() {
        assert_eq!(file_name("Run: Fix  the é bug!"), "run-fix-the-bug.md");
        assert_eq!(file_name("é"), "report.md");
        assert_eq!(file_name(&"ab ".repeat(40)).len(), 62);
    }
}
