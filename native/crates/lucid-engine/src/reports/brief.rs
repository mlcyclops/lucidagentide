// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/brief`, the engineering update from the logs and the activity of the picked repositories, and its two
//! Security exports, `/api/brief/ckl` and `/api/brief/poam`.

use std::path::Path;
use std::sync::{Arc, PoisonError};
use std::time::SystemTime;

use hyper::body::Bytes;
use lucid_features::brief::change_graph::{
    build_change_graph, build_schema_changes, render_annexes,
};
use lucid_features::brief::compliance::{build_compliance_rows, render_ckl, render_poam_csv};
use lucid_features::brief::engineering_update::{
    BriefRole, UpdateArgs, activity_totals, build_engineering_update, build_podcast_script,
    merge_updates, render_engineering_brief, render_script,
};
use lucid_session::util::{js_number, js_string};
use lucid_workspace::host_git::HostGit;
use lucid_workspace::repo_activity::{
    AnnexOptions, EngineeringUpdate, clean, fold_activity, render_repo_activity_annex,
};
use lucid_workspace::repo_collect::{
    CollectOptions, RepoSelection, period_start, report_period, window_diff,
};
use serde::Serialize;
use serde_json::Value;

use super::{Answer, Reports, internal_error, json, now_ms, posted};

/// `renderRepoActivityAnnex`'s and `foldActivity`'s own limits.
const PER_BRANCH: usize = 12;
const PER_REPO: usize = 12;

/// The parts of the address that decide what a brief holds.
#[derive(Debug, PartialEq)]
pub(crate) struct Query {
    /// `POST`: the body counts.
    pub(super) post: bool,
    pub(super) role: Option<String>,
    pub(super) since: Option<String>,
    pub(super) save: bool,
}

/// A generated brief's update and role.
pub(super) struct Last {
    pub(super) update: EngineeringUpdate,
    pub(super) role: Option<BriefRole>,
}

#[derive(Serialize)]
struct Counts {
    commits: usize,
    #[serde(rename = "PRs merged")]
    prs_merged: usize,
    shipped: usize,
    #[serde(rename = "loadBearing")]
    load_bearing: usize,
    #[serde(rename = "techDebt")]
    tech_debt: usize,
    decisions: usize,
    risks: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Generated<'a> {
    brief: &'a str,
    script_text: String,
    counts: Counts,
    role: &'a str,
    saved_rel: Option<String>,
}

#[derive(Serialize)]
struct Data<T> {
    ok: bool,
    data: T,
}

/// What a request asks a brief of.
struct Wanted {
    role: Option<BriefRole>,
    /// The role's name, empty without one.
    role_name: &'static str,
    days: u32,
    picked: Vec<RepoSelection>,
}

/// The role of the address or the body, the period and the picked repositories.
fn wanted(query: &Query, body: &Value) -> Wanted {
    let field = |name: &str| body.get(name).filter(|v| !v.is_null());
    let asked = query.role.clone().or_else(|| field("role").map(js_string));
    let (role, role_name) = match asked.as_deref() {
        Some("developer") => (Some(BriefRole::Developer), "developer"),
        Some("security") => (Some(BriefRole::Security), "security"),
        Some("manager") => (Some(BriefRole::Manager), "manager"),
        Some("executive") => (Some(BriefRole::Executive), "executive"),
        _ => (None, ""),
    };
    // `Number(x)` of nothing is 0, which is no offered period.
    let since = field("sinceDays").map_or_else(
        || {
            query
                .since
                .clone()
                .map_or(0.0, |s| js_number(&Value::String(s)))
        },
        js_number,
    );
    let picked = body
        .get("repos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|repo| {
            let path = repo.get("path")?.as_str().filter(|p| !p.is_empty())?;
            Some(RepoSelection {
                path: path.to_owned(),
                fetch: Some(repo.get("fetch") != Some(&Value::Bool(false))),
                prs: Some(repo.get("prs") == Some(&Value::Bool(true))),
            })
        })
        .collect();
    Wanted {
        role,
        role_name,
        days: report_period(since),
        picked,
    }
}

/// The two change annexes of the repository at `repo` over the period.
fn annexes(git: Option<HostGit>, repo: &str, days: u32) -> String {
    let diff = git.map_or_else(
        || Err("git is not installed".to_owned()),
        |git| window_diff(&git, repo, &period_start(days, SystemTime::now())),
    );
    let (numstat, name_status, why) = match diff {
        Ok((numstat, name_status)) => (numstat, name_status, None),
        Err(why) => (
            String::new(),
            String::new(),
            Some(format!("Not read: {}", clean(&why, 200))),
        ),
    };
    render_annexes(
        &build_change_graph(&numstat, &name_status, &format!("the last {days} days")),
        &build_schema_changes(&numstat, &name_status),
        why.as_deref(),
    )
}

impl Reports {
    pub(super) async fn brief(
        self: &Arc<Self>,
        query: Query,
        body: Bytes,
    ) -> Result<Answer, String> {
        let body = if query.post {
            let Some(body) = posted(&body) else {
                return Ok(internal_error());
            };
            body
        } else {
            Value::Null
        };
        let names = match self.saved_key_names().await {
            Ok(names) => names,
            Err(down) => return Ok(Answer::Down(down)),
        };
        self.blocking(move |reports| reports.make_brief(&query, &body, names))
            .await
    }

    fn make_brief(
        &self,
        query: &Query,
        body: &Value,
        names: Result<Vec<String>, String>,
    ) -> Answer {
        let Wanted {
            role,
            role_name,
            days,
            picked,
        } = wanted(query, body);
        let host = match self.host(names) {
            Ok(host) => host,
            Err(answer) => return answer,
        };
        let own;
        let selected: &[RepoSelection] = if picked.is_empty() {
            let workspace = host.workspace();
            own = Path::new(workspace).exists().then(|| RepoSelection {
                path: workspace.to_owned(),
                fetch: Some(false),
                prs: Some(false),
            });
            own.as_slice()
        } else {
            &picked
        };
        let activities = self.collector.collect_repo_activity(
            &host,
            selected,
            CollectOptions {
                fetch: true,
                prs: false,
                since_days: f64::from(days),
            },
        );
        let logs = self.repo_logs_update(selected.iter().map(|s| s.path.as_str()), days);
        let last = Arc::new(Last {
            update: fold_activity(&logs, &activities, days, PER_REPO),
            role,
        });
        *self.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&last));
        let update = &last.update;
        let totals = activity_totals(update);
        let counts = Counts {
            commits: totals.as_ref().map_or(0, |t| t.commits),
            prs_merged: totals.as_ref().map_or(0, |t| t.prs_merged),
            shipped: update.recently_shipped.len(),
            load_bearing: update.load_bearing_dependencies.len(),
            tech_debt: update.tech_debt.len(),
            decisions: update.upcoming_decisions.len(),
            risks: update.risks.len(),
        };
        let mut brief = render_engineering_brief(update, role);
        // Technical readers get the change graph and the schema changes of the first selected repo.
        if matches!(role, Some(BriefRole::Developer | BriefRole::Security))
            && let Some(first) = selected.first()
        {
            brief.push_str("\n\n");
            brief.push_str(&annexes(host.host_git(), &first.path, days));
        }
        // The cross-repo activity, for every role, when repos were picked.
        if !picked.is_empty() {
            brief.push_str("\n\n");
            brief.push_str(&render_repo_activity_annex(
                &activities,
                AnnexOptions {
                    per_branch: PER_BRANCH,
                    period_days: Some(days),
                },
            ));
        }
        let save = query.save || body.get("save") == Some(&Value::Bool(true));
        let saved_rel = save.then(|| {
            let role = if role_name.is_empty() {
                "executive"
            } else {
                role_name
            };
            self.briefs.save(&base36(now_ms()), role, &brief).ok()
        });
        json(&Data {
            ok: true,
            data: Generated {
                brief: &brief,
                script_text: render_script(&build_podcast_script(update, role)),
                counts,
                role: role_name,
                saved_rel: saved_rel.flatten(),
            },
        })
    }

    /// The brief's update from the repos it is about: each one's own PROGRESS.md and DECISIONS.md, dated to the period.
    fn repo_logs_update<'a>(
        &self,
        repos: impl Iterator<Item = &'a str>,
        days: u32,
    ) -> EngineeringUpdate {
        let since = period_start(days, SystemTime::now());
        let parts: Vec<(&str, EngineeringUpdate)> = repos
            .map(|repo| {
                let folder = self.config.folder.join(repo);
                let read = |name: &str| {
                    let file = folder.join(name);
                    // A pipe or a device is no log.
                    Some(&file)
                        .filter(|f| f.is_file())
                        .and_then(|f| std::fs::read(f).ok())
                        .map_or_else(String::new, |bytes| {
                            String::from_utf8_lossy(&bytes).into_owned()
                        })
                };
                let name = ws_name(repo);
                let update = build_engineering_update(&UpdateArgs {
                    label: name,
                    progress_md: &read("PROGRESS.md"),
                    decisions_md: &read("DECISIONS.md"),
                    aar: None,
                    recent_window: None,
                    since_date: Some(&since),
                });
                (name, update)
            })
            .collect();
        let parts: Vec<(&str, &EngineeringUpdate)> =
            parts.iter().map(|(name, update)| (*name, update)).collect();
        merge_updates(&parts)
    }

    /// The last generated brief, or else one of the current workspace for the last week. Blocks.
    pub(super) fn last_or_workspace(&self) -> Result<Arc<Last>, Answer> {
        if let Some(last) = &*self.last.lock().unwrap_or_else(PoisonError::into_inner) {
            return Ok(Arc::clone(last));
        }
        let workspace = self.current_workspace()?;
        let workspace = workspace.to_string_lossy();
        let repos = Some(&*workspace).filter(|w| Path::new(w).exists());
        Ok(Arc::new(Last {
            update: self.repo_logs_update(repos.into_iter(), 7),
            role: None,
        }))
    }

    /// `/api/brief/ckl`: the control crosswalk as a STIG Viewer checklist. Blocks.
    pub(super) fn ckl(&self) -> Answer {
        #[derive(Serialize)]
        struct Checklist {
            ckl: String,
            rows: usize,
            filename: String,
        }
        match self.last_or_workspace() {
            Ok(last) => {
                let update = &last.update;
                json(&Data {
                    ok: true,
                    data: Checklist {
                        ckl: render_ckl(update, &update.label),
                        rows: build_compliance_rows(update).len(),
                        filename: format!("{}-crosswalk.ckl", export_slug(&update.label)),
                    },
                })
            }
            Err(answer) => answer,
        }
    }

    /// `/api/brief/poam`: the crosswalk as a POA&M table. Blocks.
    pub(super) fn poam(&self) -> Answer {
        #[derive(Serialize)]
        struct Poam {
            csv: String,
            rows: usize,
            filename: String,
        }
        match self.last_or_workspace() {
            Ok(last) => {
                let update = &last.update;
                json(&Data {
                    ok: true,
                    data: Poam {
                        csv: render_poam_csv(update, &update.label),
                        rows: build_compliance_rows(update).len(),
                        filename: format!("{}-poam.csv", export_slug(&update.label)),
                    },
                })
            }
            Err(answer) => answer,
        }
    }
}

/// `wsName()`: the last part of a path.
fn ws_name(path: &str) -> &str {
    let separator = |c: char| c == '/' || (cfg!(windows) && c == '\\');
    path.trim_end_matches(['/', '\\'])
        .rsplit(separator)
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// A file-name stem from a report label.
fn export_slug(label: &str) -> String {
    let mut slug = String::new();
    let mut gap = false;
    for c in label.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(c);
            gap = false;
        } else {
            gap = true;
        }
    }
    slug.truncate(60);
    if slug.is_empty() {
        slug.push_str("report");
    }
    slug
}

/// `n.toString(36)` of a time.
fn base36(n: i64) -> String {
    let mut n = n.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(n % 36).expect("below 36");
        digits.push(char::from_digit(digit, 36).expect("below 36"));
        n /= 36;
        if n == 0 {
            return digits.iter().rev().collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_as_the_engine_makes_them() {
        for (label, slug) in [
            ("01-LucidAgentIDE, tools", "01-lucidagentide-tools"),
            ("  --  ", "report"),
            ("\u{e9}tude", "tude"),
        ] {
            assert_eq!(export_slug(label), slug);
        }
        assert_eq!(export_slug(&"ab ".repeat(40)).len(), 60);
        // `(1700000000000).toString(36)`.
        assert_eq!(base36(1_700_000_000_000), "loyw3v28");
        assert_eq!(base36(0), "0");
        assert_eq!(ws_name("/a/b/"), "b");
        assert_eq!(ws_name("/"), "/");
    }
}
