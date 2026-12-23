// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Find repos" in the New agent form (`desktop/renderer/repo_picker.ts`). Opening the form
//! fetches nothing: Search runs exactly the ticked sources (`GET /api/repo/choices`,
//! `GET /api/repo/github`), each list painting as its own answer lands. A pick is handed back to
//! the form, which maps it onto its Folder and Repo URL fields.

use std::sync::{Arc, Mutex, PoisonError};

use egui::{Color32, Frame, Label, RichText, Role, ScrollArea, Sense, Stroke, Ui, UiBuilder};
use lucid_api::workspace::{
    GithubRepoList, GithubVia, LocalRepoChoice, RemoteRepoChoice, RepoChoiceSource,
};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{button, text_field_hint, tooltip};
use serde_json::{Value as Json, json};

use super::super::super::{AreaCtx, EngineCall};
use super::{c, data, labeled_check};

/// `REPO_FIND_KEY`: where the two box states persist.
const FIND_KEY: &str = "lucid.repoFind.v1";
/// `.repo-pick-list{max-height:300px}`.
const LIST_H: f32 = 300.0;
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
    pub(super) fn ui(&mut self, ui: &mut Ui, p: &Palette, current: &str) -> Option<Pick> {
        Frame::new()
            .stroke(Stroke::new(1.0, c(p, "line-soft")))
            .corner_radius(8)
            .inner_margin(6)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.add(
                        Label::new(RichText::new("FIND REPOS").size(10.0).color(c(p, "txt-4")))
                            .selectable(false),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let any = self.checks.local || self.checks.github;
                        let go = ui.add_enabled_ui(any, |ui| button(ui, "Search")).inner;
                        let go = tooltip(go, "Search the checked sources");
                        if go.clicked() {
                            self.find(self.checks);
                        }
                    });
                });
                let before = self.checks;
                let name = "On this machine";
                tooltip(
                    labeled_check(ui, &mut self.checks.local, name, name),
                    "Git checkouts in the workspace, recent workspaces and live agents' folders",
                );
                let name = "On GitHub (GitHub CLI)";
                tooltip(
                    labeled_check(ui, &mut self.checks.github, name, name),
                    "Your repositories, listed with the GitHub CLI sign-in (or a saved GitHub token)",
                );
                self.dirty |= before != self.checks;
            });
        if !self.asked.local && !self.asked.github {
            return None;
        }
        text_field_hint(
            ui,
            &mut self.filter,
            "Filter repositories",
            "Filter repositories",
        );
        Frame::new()
            .fill(c(p, "bg-1"))
            .stroke(Stroke::new(1.0, c(p, "line-soft")))
            .corner_radius(8)
            .inner_margin(4)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ScrollArea::vertical()
                    .id_salt("fleet-spawn-repos")
                    .max_height(LIST_H)
                    .show(ui, |ui| self.list(ui, p, current))
                    .inner
            })
            .inner
    }

    fn list(&mut self, ui: &mut Ui, p: &Palette, current: &str) -> Option<Pick> {
        let mut pick = None;
        if self.asked.local {
            pick = self.local_section(ui, p, current);
        }
        if self.asked.github {
            pick = self.github_section(ui, p).or(pick);
        }
        pick
    }

    /// True when the filter is empty or one of `parts` holds it.
    fn hit(&self, parts: &[&str]) -> bool {
        let needle = self.filter.trim().to_lowercase();
        needle.is_empty() || parts.iter().any(|s| s.to_lowercase().contains(&needle))
    }

    fn local_section(&mut self, ui: &mut Ui, p: &Palette, current: &str) -> Option<Pick> {
        heading(ui, p, "On this machine");
        let Some((_, all)) = &self.local.got else {
            note(ui, p, "Searching this machine\u{2026}", "txt-4");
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
            if local_row(ui, p, r, &cur) {
                picked = Some((r.path.clone(), r.name.clone()));
            }
        }
        if !any {
            let text = if self.filter.trim().is_empty() {
                "No repositories found next to the workspace"
            } else {
                "No local match"
            };
            note(ui, p, text, "txt-4");
        }
        let (path, name) = picked?;
        self.picked = norm(&path);
        Some(Pick::Local { path, name })
    }

    fn github_section(&mut self, ui: &mut Ui, p: &Palette) -> Option<Pick> {
        let Some((_, g)) = &self.github.got else {
            heading(ui, p, "On GitHub");
            let text = "Asking GitHub through the GitHub CLI\u{2026}";
            note(ui, p, text, "txt-4");
            return None;
        };
        if g.via == GithubVia::None {
            heading(ui, p, "On GitHub");
            note(ui, p, SIGN_IN, "txt-4");
            return None;
        }
        let title = if g.via == GithubVia::Gh {
            "On GitHub (GitHub CLI sign-in)"
        } else {
            "On GitHub"
        };
        let mut refresh = false;
        let mut picked = None;
        ui.horizontal(|ui| {
            heading(ui, p, title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = button(ui, "Refresh");
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(Role::Button, true, "Fetch the list again")
                });
                refresh = tooltip(r, "Fetch the list again").clicked();
            });
        });
        if let Some(e) = &g.error {
            note(ui, p, e, "amber");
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
                if github_row(ui, p, r, &self.picked) {
                    picked = Some((r.clone_url.clone(), r.slug.clone(), r.name.clone(), g.via));
                }
            }
            if !any {
                let text = if self.filter.trim().is_empty() {
                    "Every GitHub repository you have is already on this machine"
                } else {
                    "No GitHub match"
                };
                note(ui, p, text, "txt-4");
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

fn heading(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        Label::new(
            RichText::new(text.to_uppercase())
                .size(10.0)
                .strong()
                .color(c(p, "txt-4")),
        )
        .selectable(false)
        .truncate(),
    );
}

/// `.repo-pick-empty`: a wrapping line under a heading.
fn note(ui: &mut Ui, p: &Palette, text: &str, color: &str) {
    ui.add(Label::new(RichText::new(text).size(11.0).color(c(p, color))).wrap());
}

/// A local row, selected when its folder is `cur`; true when clicked.
fn local_row(ui: &mut Ui, p: &Palette, r: &LocalRepoChoice, cur: &str) -> bool {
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
        p,
        &Row {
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

fn github_row(ui: &mut Ui, p: &Palette, r: &RemoteRepoChoice, picked: &str) -> bool {
    let src = if r.private { "private" } else { "public" };
    let sub = if r.description.is_empty() {
        "Not on this machine yet: picking it clones it"
    } else {
        &r.description
    };
    let resp = row(
        ui,
        p,
        &Row {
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
    name: &'a str,
    src: &'a str,
    sub: &'a str,
    on: bool,
}

/// `.repo-pick-row`: name and source on one line, the detail under it, both ellipsized.
fn row(ui: &mut Ui, p: &Palette, row: &Row<'_>) -> egui::Response {
    let &Row { name, src, sub, on } = row;
    let accent = c(p, "accent");
    let (fill, line) = if on {
        (accent.gamma_multiply(0.12), accent.gamma_multiply(0.45))
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT)
    };
    let resp = ui
        .scope_builder(
            UiBuilder::new().id_salt((name, sub)).sense(Sense::click()),
            |ui| {
                let hover = ui.response().hovered() && !on;
                Frame::new()
                    .fill(if hover { c(p, "bg-2") } else { fill })
                    .stroke(Stroke::new(1.0, line))
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let dim = RichText::new(src).size(10.0).color(c(p, "txt-4"));
                                    ui.add(Label::new(dim).selectable(false));
                                    ui.with_layout(
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            let strong = RichText::new(name).size(11.5).strong();
                                            ui.add(Label::new(strong).selectable(false).truncate());
                                        },
                                    );
                                },
                            );
                        });
                        let dim = RichText::new(sub).size(10.5).color(c(p, "txt-3"));
                        ui.add(Label::new(dim).selectable(false).truncate());
                    });
            },
        )
        .response;
    // The detail tells two checkouts with the same folder name apart.
    let label = format!("{name}, {src}, {sub}");
    resp.widget_info(|| egui::WidgetInfo::selected(Role::Button, true, on, &label));
    resp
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
