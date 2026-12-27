// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Find repos" in the New agent form (`desktop/renderer/repo_picker.ts`). Opening the form
//! fetches nothing: Search runs exactly the ticked sources (`GET /api/repo/choices`,
//! `GET /api/repo/github`), each list painting as its own answer lands. A pick is handed back to
//! the form, which maps it onto its Folder and Repo URL fields.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, Rect, Role, ScrollArea, Sense, Stroke, Ui, Vec2, pos2, vec2};
use lucid_api::workspace::{
    GithubRepoList, GithubVia, LocalRepoChoice, RemoteRepoChoice, RepoChoiceSource,
};
use lucid_ui_kit::look::look;
use lucid_ui_kit::paint::{alpha, paint_icon};
use lucid_ui_kit::parts::{Button, TextInput};
use lucid_ui_kit::type_scale::{CAPTION, LABEL, MICRO, TINY, TypeStyle};
use lucid_ui_kit::widgets::tooltip;
use serde_json::{Value as Json, json};

use super::super::super::{AreaCtx, EngineCall};
use super::super::skin::{IconBtn, at, check, line_in};
use super::data;

/// `REPO_FIND_KEY`: where the two box states persist.
const FIND_KEY: &str = "lucid.repoFind.v1";
/// `.repo-pick-list{max-height:300px}`.
const LIST_H: f32 = 300.0;
/// `.repo-pick-find-t`, `.repo-pick-src` and `.repo-pick-h`.
const TITLE: TypeStyle = TINY.weight(700.0).spacing(0.4);
const SOURCE: TypeStyle = CAPTION.spacing(0.0);
const HEADING: TypeStyle = TypeStyle::new(9.5).weight(700.0).spacing(0.76);
const NO_ANSWER: &str = "The engine did not answer.";
const SIGN_IN: &str = "Sign in with the GitHub CLI (gh auth login) or save a GitHub token to list your repositories here.";

/// A repo the user picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Pick {
    Local {
        path: String,
        name: String,
    },
    Github {
        clone_url: String,
        slug: String,
        name: String,
        /// How it was listed, which is also how the engine authenticates the clone.
        via: GithubVia,
    },
}

/// Which sources are ticked or were asked for.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Sources {
    local: bool,
    github: bool,
}

/// One source's latest request: its number, and the answer once it landed.
#[derive(Debug)]
struct Slot<T> {
    seq: u64,
    got: Option<(u64, T)>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self { seq: 0, got: None }
    }
}

#[derive(Debug, Default)]
struct Inbox {
    local: Option<(u64, Vec<LocalRepoChoice>)>,
    github: Option<(u64, GithubRepoList)>,
}

fn lock(m: &Mutex<Inbox>) -> std::sync::MutexGuard<'_, Inbox> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the newest request's answer: replies land in any order and several may land between frames.
pub(super) fn keep_newest<T>(slot: &mut Option<(u64, T)>, seq: u64, value: T) {
    if slot.as_ref().is_none_or(|(held, _)| *held < seq) {
        *slot = Some((seq, value));
    }
}

/// The picker's state; a new form starts a new one.
#[derive(Debug, Default)]
pub(super) struct RepoPicker {
    checks: Sources,
    /// The boxes changed and are not yet stored.
    dirty: bool,
    asked: Sources,
    /// Requests to send on the next pump; `refresh` bypasses the engine's GitHub cache.
    want: Sources,
    refresh: bool,
    local: Slot<Vec<LocalRepoChoice>>,
    github: Slot<GithubRepoList>,
    filter: String,
    /// The picked row: a normalized folder, or `gh:<slug>`.
    picked: String,
    inbox: Arc<Mutex<Inbox>>,
}

fn norm(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for ch in path.chars() {
        let ch = if ch == '\\' { '/' } else { ch };
        if ch != '/' || !out.ends_with('/') {
            out.extend(ch.to_lowercase());
        }
    }
    if out.ends_with('/') {
        out.pop();
    }
    out
}

fn source_label(s: RepoChoiceSource) -> &'static str {
    match s {
        RepoChoiceSource::Workspace => "workspace",
        RepoChoiceSource::Lane => "an agent works here",
        RepoChoiceSource::Recent => "recent",
        RepoChoiceSource::Report => "in reports",
        RepoChoiceSource::Nearby => "in the workspace",
        RepoChoiceSource::Clone => "LUCID clone",
        _ => "",
    }
}

/// `providerLabel` over the wire's provider string.
fn provider_name(p: &str) -> &'static str {
    match p {
        "github" => "GitHub",
        "gitlab" => "GitLab",
        "azure" => "Azure DevOps",
        "bitbucket" => "Bitbucket",
        _ => "Git",
    }
}

impl RepoPicker {
    /// Reads the stored box states for a newly opened form.
    pub(super) fn load(&mut self, ctx: &AreaCtx<'_>) {
        let v: Json = ctx
            .prefs()
            .get(FIND_KEY)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let on = |k: &str| v.get(k).and_then(Json::as_bool) == Some(true);
        self.checks = Sources {
            local: on("local"),
            github: on("github"),
        };
    }

    /// Stores changed boxes, sends the searches asked for and lands their answers.
    pub(super) fn pump(&mut self, ctx: &AreaCtx<'_>) {
        if std::mem::take(&mut self.dirty) {
            let v = json!({"local": self.checks.local, "github": self.checks.github});
            // A store that cannot write leaves the boxes per form, as the renderer does.
            let _ = ctx.prefs().set(FIND_KEY, &v.to_string());
        }
        let want = std::mem::take(&mut self.want);
        let refresh = std::mem::take(&mut self.refresh);
        if want.local {
            let (inbox, seq) = (Arc::clone(&self.inbox), self.local.seq);
            ctx.engine().call(
                EngineCall::get("/api/repo/choices"),
                Box::new(move |r| {
                    let rows = r
                        .ok()
                        .and_then(|b| serde_json::from_value(data(&b)?).ok())
                        .unwrap_or_default();
                    keep_newest(&mut lock(&inbox).local, seq, rows);
                }),
            );
        }
        if want.github {
            let (inbox, seq) = (Arc::clone(&self.inbox), self.github.seq);
            let path = if refresh {
                "/api/repo/github?refresh=1"
            } else {
                "/api/repo/github"
            };
            ctx.engine().call(
                EngineCall::get(path),
                Box::new(move |r| {
                    let list = r
                        .ok()
                        .and_then(|b| serde_json::from_value(data(&b)?).ok())
                        .unwrap_or_else(no_answer);
                    keep_newest(&mut lock(&inbox).github, seq, list);
                }),
            );
        }
        let mut i = lock(&self.inbox);
        // An older answer (a re-search, a refresh) never overwrites a newer one.
        if let Some(got) = i.local.take()
            && got.0 == self.local.seq
        {
            self.local.got = Some(got);
        }
        if let Some(got) = i.github.take()
            && got.0 == self.github.seq
        {
            self.github.got = Some(got);
        }
    }

    fn find(&mut self, run: Sources) {
        if run.local {
            self.asked.local = true;
            self.want.local = true;
            self.local.seq += 1;
            self.local.got = None;
        }
        if run.github {
            self.asked.github = true;
            self.want.github = true;
            self.github.seq += 1;
            self.github.got = None;
            self.refresh = false;
        }
    }

    /// Draws the section; `current` is the folder the form holds. Returns a row clicked.
    pub(super) fn ui(&mut self, ui: &mut Ui, current: &str) -> Option<Pick> {
        let l = look(ui.ctx());
        boxed(
            ui,
            egui::Margin::symmetric(8, 5),
            l.bg_1.gamma_multiply(0.0),
            |ui| {
                let any = self.checks.local || self.checks.github;
                let button = Button::new("Search").icon("search").icon_size(11.0);
                let size = vec2(ui.available_width(), l.button.height());
                let (row, _) = ui.allocate_exact_size(size, Sense::hover());
                let go = row.with_min_x(row.right() - button.measure(ui));
                let title = row.with_max_x(go.left() - 6.0);
                line_in(ui, title, TITLE, "FIND REPOS", l.txt_4);
                let go = at(ui, go, "search", |ui| ui.add_enabled(any, button));
                if tooltip(go, "Search the checked sources").clicked() {
                    self.find(self.checks);
                }
                let before = self.checks;
                for (on, name, tip) in [
                    (
                        &mut self.checks.local,
                        "On this machine",
                        "Git checkouts in the workspace, recent workspaces and live agents' folders",
                    ),
                    (
                        &mut self.checks.github,
                        "On GitHub (GitHub CLI)",
                        "Your repositories, listed with the GitHub CLI sign-in (or a saved GitHub token)",
                    ),
                ] {
                    ui.add_space(3.0);
                    tooltip(check(ui, on, name, name, (SOURCE, l.txt_3)), tip);
                    ui.add_space(1.0);
                }
                self.dirty |= before != self.checks;
            },
        );
        if !self.asked.local && !self.asked.github {
            return None;
        }
        ui.add_space(6.0);
        let name = "Filter repositories";
        ui.add(
            TextInput::new(&mut self.filter, name)
                .part(&l.spawn_input)
                .hint(name),
        );
        ui.add_space(6.0);
        boxed(ui, egui::Margin::same(3), l.bg_1, |ui| {
            ScrollArea::vertical()
                .id_salt("fleet-spawn-repos")
                .max_height(LIST_H)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    lucid_ui_kit::clip::report_clip(ui);
                    let pick = self.list(ui, current);
                    // `.repo-pick-list { gap: 1px }` and the refresh button over the first row.
                    lucid_ui_kit::clip::report_tight(ui.ctx(), ui.min_rect(), 1.0);
                    pick
                })
                .inner
        })
    }

    fn list(&mut self, ui: &mut Ui, current: &str) -> Option<Pick> {
        let mut pick = None;
        if self.asked.local {
            pick = self.local_section(ui, current);
        }
        if self.asked.github {
            pick = self.github_section(ui).or(pick);
        }
        pick
    }

    /// True when the filter is empty or one of `parts` holds it.
    fn hit(&self, parts: &[&str]) -> bool {
        let needle = self.filter.trim().to_lowercase();
        needle.is_empty() || parts.iter().any(|s| s.to_lowercase().contains(&needle))
    }

    fn local_section(&mut self, ui: &mut Ui, current: &str) -> Option<Pick> {
        heading(ui, "On this machine");
        let Some((_, all)) = &self.local.got else {
            note(ui, "Searching this machine\u{2026}", false);
            return None;
        };
        let cur = if self.picked.is_empty() {
            norm(current)
        } else {
            self.picked.clone()
        };
        let mut any = false;
        let mut picked = None;
        for r in all
            .iter()
            .filter(|r| self.hit(&[&r.name, &r.slug, &r.branch, &r.path]))
        {
            any = true;
            if local_row(ui, r, &cur) {
                picked = Some((r.path.clone(), r.name.clone()));
            }
        }
        if !any {
            let text = if self.filter.trim().is_empty() {
                "No repositories found next to the workspace"
            } else {
                "No local match"
            };
            note(ui, text, false);
        }
        let (path, name) = picked?;
        self.picked = norm(&path);
        Some(Pick::Local { path, name })
    }

    fn github_section(&mut self, ui: &mut Ui) -> Option<Pick> {
        let Some((_, g)) = &self.github.got else {
            heading(ui, "On GitHub");
            let text = "Asking GitHub through the GitHub CLI\u{2026}";
            note(ui, text, false);
            return None;
        };
        if g.via == GithubVia::None {
            heading(ui, "On GitHub");
            note(ui, SIGN_IN, false);
            return None;
        }
        let title = if g.via == GithubVia::Gh {
            "On GitHub (GitHub CLI sign-in)"
        } else {
            "On GitHub"
        };
        let mut refresh = false;
        let mut picked = None;
        // `.repo-pick-refresh` makes this heading 20 px high within its padding.
        let top = heading_of(ui, title, 20.0);
        let again = Rect::from_min_size(
            pos2(top.right() - 20.0 - 7.0, top.top() + 6.0),
            Vec2::splat(20.0),
        );
        let name = "Fetch the list again";
        let btn = IconBtn {
            part: &look(ui.ctx()).group_button,
            icon: ("refresh", 11.0),
            name,
            tip: name,
            ink: None,
        };
        refresh |= at(ui, again, "refresh", |ui| btn.sized(ui, Vec2::splat(20.0))).clicked();
        if let Some(e) = &g.error {
            note(ui, e, true);
        } else {
            let cloned = |slug: &str| {
                self.local
                    .got
                    .iter()
                    .flat_map(|(_, l)| l)
                    .any(|l| l.slug.eq_ignore_ascii_case(slug))
            };
            let mut any = false;
            for r in g
                .repos
                .iter()
                .filter(|r| !cloned(&r.slug) && self.hit(&[&r.slug, &r.description]))
            {
                any = true;
                if github_row(ui, r, &self.picked) {
                    picked = Some((r.clone_url.clone(), r.slug.clone(), r.name.clone(), g.via));
                }
            }
            if !any {
                let text = if self.filter.trim().is_empty() {
                    "Every GitHub repository you have is already on this machine"
                } else {
                    "No GitHub match"
                };
                note(ui, text, false);
            }
        }
        if refresh {
            self.find(Sources {
                local: false,
                github: true,
            });
            self.refresh = true;
        }
        let (clone_url, slug, name, via) = picked?;
        self.picked = github_key(&slug);
        Some(Pick::Github {
            clone_url,
            slug,
            name,
            via,
        })
    }
}

fn github_key(slug: &str) -> String {
    format!("gh:{}", slug.to_lowercase())
}

fn no_answer() -> GithubRepoList {
    // `GithubRepoList` is non_exhaustive, so it is built through its wire form.
    serde_json::from_value(json!({"repos": [], "via": "gh", "error": NO_ANSWER}))
        .expect("a fixed repo list parses")
}

/// A full-width box with a soft border (`.repo-pick-find`, `.repo-pick-list`).
fn boxed<R>(ui: &mut Ui, pad: egui::Margin, fill: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let l = look(ui.ctx());
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, l.line_soft))
        .corner_radius(8)
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            add(ui)
        })
        .inner
}

/// `.repo-pick-h`: the name of a source in capitals; returns its row.
fn heading(ui: &mut Ui, text: &str) -> Rect {
    heading_of(ui, text, HEADING.line_px())
}

fn heading_of(ui: &mut Ui, text: &str, height: f32) -> Rect {
    let l = look(ui.ctx());
    let size = vec2(ui.available_width(), height + 9.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let words = Rect::from_min_max(rect.min + vec2(7.0, 6.0), rect.max - vec2(34.0, 3.0));
    line_in(ui, words, HEADING, &text.to_uppercase(), l.txt_4);
    rect
}

/// `.repo-pick-empty`: a wrapping line under a heading; `bad` when the list could not be read.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "a plain note or one about a failure"
)]
fn note(ui: &mut Ui, text: &str, bad: bool) {
    let l = look(ui.ctx());
    let pad = egui::Margin {
        left: 8,
        right: 8,
        top: 4,
        bottom: 7,
    };
    egui::Frame::new().inner_margin(pad).show(ui, |ui| {
        let ink = if bad { l.amber } else { l.txt_4 };
        CAPTION.line(1.45).label(ui, text, ink);
    });
}

/// A local row, selected when its folder is `cur`; true when clicked.
fn local_row(ui: &mut Ui, r: &LocalRepoChoice, cur: &str) -> bool {
    let src = if r.worktree {
        "worktree"
    } else {
        source_label(r.source)
    };
    let to = match (r.slug.as_str(), r.is_git) {
        ("", true) => "local only, no remote".to_owned(),
        ("", false) => "not a git repo".to_owned(),
        (slug, _) => format!("-> {slug}"),
    };
    let sub = if r.branch.is_empty() {
        to
    } else {
        format!("{} {to}", r.branch)
    };
    let resp = row(
        ui,
        &Row {
            icon: if r.is_git { "git" } else { "folder" },
            name: &r.name,
            src,
            sub: &sub,
            on: norm(&r.path) == cur,
        },
    );
    let branch = match r.branch.as_str() {
        _ if !r.is_git => "Not a git repository".to_owned(),
        "" => "Branch: detached".to_owned(),
        b => format!("Branch: {b}"),
    };
    let mut tip = format!("{}\n{branch}", r.path);
    if !r.slug.is_empty() {
        let to = ["\nPushes to ", provider_name(&r.provider), " ", &r.slug];
        tip.extend(to);
    }
    if r.worktree {
        tip.push_str("\nA git worktree");
    }
    resp.on_hover_text(tip).clicked()
}

fn github_row(ui: &mut Ui, r: &RemoteRepoChoice, picked: &str) -> bool {
    let src = if r.private { "private" } else { "public" };
    let sub = if r.description.is_empty() {
        "Not on this machine yet: picking it clones it"
    } else {
        &r.description
    };
    let resp = row(
        ui,
        &Row {
            icon: "download",
            name: &r.slug,
            src,
            sub,
            on: picked == github_key(&r.slug),
        },
    );
    let tip = [
        r.slug.as_str(),
        r.description.as_str(),
        if r.private { "Private" } else { "Public" },
        "Picking it clones it, reusing an existing clone in the same folder.",
    ];
    let tip: Vec<&str> = tip.into_iter().filter(|s| !s.is_empty()).collect();
    resp.on_hover_text(tip.join("\n")).clicked()
}

/// What one list row shows.
struct Row<'a> {
    icon: &'a str,
    name: &'a str,
    src: &'a str,
    sub: &'a str,
    on: bool,
}

/// `.repo-pick-row`: name and source on one line, the detail under it, both ellipsized.
fn row(ui: &mut Ui, row: &Row<'_>) -> egui::Response {
    const NAME: TypeStyle = LABEL.weight(600.0).line(1.4);
    const SRC: TypeStyle = TINY.line(1.4);
    const SUB: TypeStyle = MICRO.line(1.4);
    let &Row {
        icon,
        name,
        src,
        sub,
        on,
    } = row;
    let l = look(ui.ctx());
    // `padding: 5px 7px` in a 1 px border, the two lines 1 px apart. The kit audit wants 6 px
    // between the rows; the box is painted 2 px larger than what takes the press.
    let inner = NAME.line_px() + 1.0 + SUB.line_px();
    let size = vec2(ui.available_width(), inner + 13.0);
    let (cell, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui.interact(
        cell.shrink2(vec2(0.0, 3.0)),
        ui.scope_id().with(("repo", name, sub)),
        Sense::click(),
    );
    let rect = cell.shrink2(vec2(0.0, 0.5));
    let (fill, line) = if on {
        let line = lucid_ui_kit::paint::mix(l.accent, 0.45, l.line);
        (alpha(l.accent, 0.12), line)
    } else if resp.hovered() || resp.has_focus() {
        (l.bg_2, Color32::TRANSPARENT)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT)
    };
    let p = ui.painter();
    let kind = egui::StrokeKind::Inside;
    p.rect(rect, 7.0, fill, Stroke::new(1.0, line), kind);
    let glyph = Rect::from_min_size(rect.min + vec2(8.0, 7.5), Vec2::splat(13.0));
    let tint = if icon == "download" {
        l.txt_3
    } else {
        l.accent_2
    };
    paint_icon(p, glyph, icon, tint);
    let (left, right) = (glyph.right() + 6.0, rect.right() - 8.0);
    let top = rect.top() + 6.0;
    let g = SRC.one_line(ui.ctx(), src, l.txt_4, f32::INFINITY);
    let end = right - g.size().x;
    p.galley(pos2(end, top + NAME.line_px() - g.size().y), g, l.txt_4);
    let g = NAME.one_line(ui.ctx(), name, l.txt, (end - 8.0 - left).max(0.0));
    p.galley(pos2(left, top), g, l.txt);
    let under = Rect::from_min_max(pos2(left, top + NAME.line_px()), pos2(right, rect.bottom()));
    let words = ui.interact(under, resp.id.with("detail"), Sense::hover());
    words.widget_info(|| egui::WidgetInfo::labeled(Role::Label, true, sub));
    let g = SUB.one_line(ui.ctx(), sub, l.txt_3, (right - left).max(0.0));
    p.galley(pos2(left, top + NAME.line_px() + 1.0), g, l.txt_3);
    // The detail tells two checkouts with the same folder name apart.
    let label = format!("{name}, {src}, {sub}");
    resp.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, on, &label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::norm;

    #[test]
    fn folders_match_whatever_their_slashes_and_case() {
        assert_eq!(norm(r"C:\Users\Me\\App\"), "c:/users/me/app");
        assert_eq!(norm("/home/me/app/"), "/home/me/app");
    }
}
