// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! "Find repos" in the New agent form against a fake engine: the two sources, the filter, what a
//! pick puts in the form, the list states, and after stills with a box audit.

use std::sync::{Arc, Mutex};

use egui::Vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, SnapshotOptions, SnapshotResults};
use lucid_ui::areas::{
    Area, AreaCtx, Engine, EngineCall, EngineError, EngineReply, MemPrefs, Requests, UiPrefs, fleet,
};
use lucid_ui_kit::audit::audit_harness;
use lucid_ui_kit::theme::{self, Palette};
use serde_json::{Value, json};

const WIDE: Vec2 = Vec2::new(1320.0, 860.0);
const NARROW: Vec2 = Vec2::new(940.0, 600.0);

const EMPTY: &str = include_str!("../../../fixtures/lucid-ui/fleet/status_empty.json");
const BOARDS_NONE: &str = include_str!("../../../fixtures/lucid-ui/fleet/boards_none.json");
const CONFIG: &str = include_str!("../../../fixtures/lucid-ui/fleet/spawn/config.json");
const WS: &str = "/home/me/projects/lucidagentide";
const URL: &str = "https://github.com/acme/widgets.git";

const CHOICES: &str = "/api/repo/choices";
const GITHUB: &str = "/api/repo/github";
const REFRESH: &str = "/api/repo/github?refresh=1";

const FOLDER: &str = "The folder this agent works in";
const REPO_URL: &str = "A GitHub, GitLab or Azure DevOps repository URL to clone";
const TOKEN: &str = "Personal access token for this repository host";
const LOCAL_BOX: &str = "On this machine";
const GITHUB_BOX: &str = "On GitHub (GitHub CLI)";
const FILTER: &str = "Filter repositories";
const DEMO_ROW: &str = "demo, recent, main local only, no remote";
const NOTES_ROW: &str = "notes, recent, not a git repo";
const OWN_ROW: &str = "lucidagentide, workspace, master -> acme/lucidagentide";
const GADGET_ROW: &str = "acme/gadgets, private, Gadget service";
const SPROCKET_ROW: &str = "acme/sprockets, public, Not on this machine yet: picking it clones it";
const NAME: &str = "A name for this agent";

fn local_list() -> Value {
    let row = |path: &str, name: &str, source: &str, git: bool, branch: &str, slug: &str| {
        json!({"path": path, "name": name, "source": source, "isGit": git, "branch": branch,
               "slug": slug, "provider": if slug.is_empty() { "" } else { "github" }, "worktree": false})
    };
    json!({"ok": true, "data": [
        row(WS, "lucidagentide", "workspace", true, "master", "acme/lucidagentide"),
        row("/home/me/projects/demo", "demo", "recent", true, "main", ""),
        row("/home/me/notes", "notes", "recent", false, "", ""),
    ]})
}

fn github_list(via: &str, error: Option<&str>) -> String {
    let repo = |slug: &str, private: bool, description: &str| {
        json!({"slug": slug, "name": slug.split('/').next_back(),
               "cloneUrl": format!("https://github.com/{slug}.git"), "private": private,
               "pushedAt": 1, "description": description})
    };
    let repos = if via == "none" || error.is_some() {
        json!([])
    } else {
        json!([
            repo("acme/lucidagentide", true, "already cloned here"),
            repo("acme/gadgets", true, "Gadget service"),
            repo("acme/sprockets", false, ""),
        ])
    };
    let mut data = json!({"repos": repos, "via": via});
    if let Some(e) = error {
        data["error"] = e.into();
    }
    json!({"ok": true, "data": data}).to_string()
}

/// Path and body of one recorded call.
type Asked = (String, Option<String>);

struct Fake {
    github: String,
    local: Value,
    workspace: &'static str,
    put: &'static str,
    /// `None` leaves the spawn in flight.
    spawn: Option<&'static str>,
    vault: &'static str,
    /// Paths whose replies wait for [`release`].
    hold: Vec<&'static str>,
    held: Mutex<Vec<(String, EngineReply)>>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl std::fmt::Debug for Fake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Fake")
    }
}

impl Fake {
    fn answer(&self, path: &str) -> Option<String> {
        let ok = |data: Value| json!({"ok": true, "data": data}).to_string();
        Some(match path {
            "/api/fleet/status" => EMPTY.to_owned(),
            "/api/fleet/boards" => BOARDS_NONE.to_owned(),
            "/api/workspace" => ok(json!({"current": self.workspace})),
            "/api/vault/put" => self.put.to_owned(),
            "/api/vault/list" => ok(json!({"status": {"state": self.vault}, "entries": []})),
            "/api/config" => CONFIG.to_owned(),
            "/api/asksage" => ok(json!({"configured": false, "only": false})),
            "/api/managed" => ok(json!({"managed": false, "asksageOnly": false})),
            "/api/local-providers" => ok(json!({"providers": []})),
            "/api/auth" => ok(json!({"gateway": [], "majors": [], "others": []})),
            CHOICES => self.local.to_string(),
            GITHUB | REFRESH => self.github.clone(),
            "/api/fleet/spawn" => self.spawn?.to_owned(),
            "/api/fleet/runtime/prepare" => ok(json!({})),
            other => panic!("unexpected call {other}"),
        })
    }
}

impl Engine for Fake {
    fn call(&self, call: EngineCall, reply: EngineReply) {
        self.asked
            .lock()
            .expect("lock")
            .push((call.path.clone(), call.body.clone()));
        if self.hold.contains(&call.path.as_str()) {
            self.held.lock().expect("lock").push((call.path, reply));
        } else if let Some(body) = self.answer(&call.path) {
            reply(Ok::<_, EngineError>(body));
        }
    }

    fn is_running(&self) -> bool {
        true
    }
}

struct State {
    area: Box<dyn Area>,
    engine: Fake,
    prefs: MemPrefs,
    palette: &'static Palette,
    applied: bool,
}

/// The open New agent form.
fn form(theme_id: &str, size: Vec2, tune: impl FnOnce(&mut Fake)) -> Harness<'static, State> {
    let mut engine = Fake {
        github: github_list("gh", None),
        local: local_list(),
        workspace: WS,
        put: r#"{"ok":true,"data":{}}"#,
        spawn: None,
        vault: "ok",
        hold: Vec::new(),
        held: Mutex::default(),
        asked: Arc::default(),
    };
    tune(&mut engine);
    let state = State {
        area: fleet::area(),
        engine,
        prefs: MemPrefs::default(),
        palette: theme::palette(theme_id).expect("theme"),
        applied: false,
    };
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, s: &mut State| {
            let requests = Requests::default();
            if !lucid_ui_kit::look::enabled(ui.ctx()) {
                lucid_ui_kit::look::enable(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            if !s.applied {
                theme::apply(ui.ctx(), s.palette);
                s.applied = true;
            }
            let ctx = AreaCtx::new(s.palette, &requests, &s.engine).with_prefs(&s.prefs);
            egui::Frame::new()
                .fill(s.palette.color("bg-1").unwrap_or_default())
                .inner_margin(12)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    s.area.ui(ui, &ctx);
                });
        },
        state,
    );
    h.run();
    h.get_by_label("+ Agent").click();
    h.run();
    h
}

fn dark() -> Harness<'static, State> {
    form("lucid-dark", WIDE, |_| {})
}

fn click(h: &mut Harness<'_, State>, label: &str) {
    // A box and its words share a name; either toggles it.
    let first = |h: &Harness<'_, State>| {
        h.query_all_by_label(label)
            .next()
            .unwrap_or_else(|| panic!("no {label}"))
            .scroll_to_me();
    };
    first(h);
    h.run();
    h.query_all_by_label(label).next().expect("node").click();
    h.run();
}

fn search(h: &mut Harness<'_, State>, boxes: &[&str]) {
    for b in boxes {
        click(h, b);
    }
    click(h, "Search");
}

fn type_into(h: &mut Harness<'_, State>, label: &str, text: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).focus();
    h.run();
    h.get_by_label(label).type_text(text);
    h.run();
}

fn value(h: &Harness<'_, State>, label: &str) -> String {
    h.get_by_label(label).value().unwrap_or_default()
}

fn asked(h: &Harness<'_, State>) -> Vec<String> {
    let calls = h.state().engine.asked.lock().expect("lock");
    calls
        .iter()
        .map(|(p, _)| p.clone())
        .filter(|p| p.starts_with("/api/repo/"))
        .collect()
}

fn has(h: &Harness<'_, State>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

fn selected(h: &Harness<'_, State>, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

#[test]
fn nothing_is_fetched_until_search_and_the_boxes_are_remembered() {
    let mut h = dark();
    assert!(h.get_by_label("Search").accesskit_node().is_disabled());
    click(&mut h, LOCAL_BOX);
    assert_eq!(asked(&h), Vec::<String>::new(), "a ticked box still waits");
    assert_eq!(
        h.state().prefs.get("lucid.repoFind.v1").as_deref(),
        Some(r#"{"local":true,"github":false}"#)
    );
    // A new form reads the stored boxes and still fetches nothing.
    click(&mut h, "Close the new-agent form");
    click(&mut h, "+ Agent");
    assert_eq!(asked(&h), Vec::<String>::new());
    click(&mut h, "Search");
    assert_eq!(asked(&h), [CHOICES], "only the ticked source runs");
}

#[test]
fn both_sources_list_and_github_leaves_out_what_is_cloned_here() {
    let mut h = dark();
    search(&mut h, &[LOCAL_BOX, GITHUB_BOX]);
    assert_eq!(asked(&h), [CHOICES, GITHUB]);
    for label in [
        OWN_ROW,
        DEMO_ROW,
        NOTES_ROW,
        GADGET_ROW,
        SPROCKET_ROW,
        "master -> acme/lucidagentide",
        "main local only, no remote",
        "not a git repo",
        "Gadget service",
        "Not on this machine yet: picking it clones it",
    ] {
        assert!(
            has(&h, label) || h.query_all_by_label(label).next().is_some(),
            "{label}"
        );
    }
    assert!(!has(&h, "acme/lucidagentide, private, already cloned here"));
    assert!(selected(&h, OWN_ROW), "the form's folder shows as selected");
    assert!(!selected(&h, DEMO_ROW));
}

#[test]
fn the_filter_narrows_both_lists() {
    let mut h = dark();
    search(&mut h, &[LOCAL_BOX, GITHUB_BOX]);
    type_into(&mut h, FILTER, "gadget");
    assert!(has(&h, GADGET_ROW));
    assert!(!has(&h, SPROCKET_ROW) && !has(&h, DEMO_ROW));
    h.get_by_label("No local match");
    type_into(&mut h, FILTER, "zzz");
    h.get_by_label("No GitHub match");
}

#[test]
fn a_local_pick_fills_the_folder_and_clears_the_url() {
    let mut h = dark();
    click(&mut h, "Clone from a URL");
    type_into(&mut h, REPO_URL, URL);
    search(&mut h, &[LOCAL_BOX]);
    click(&mut h, DEMO_ROW);
    assert_eq!(value(&h, FOLDER), "/home/me/projects/demo");
    assert_eq!(value(&h, REPO_URL), "");
    assert_eq!(
        h.get_by_label("A name for this agent")
            .accesskit_node()
            .placeholder(),
        Some("demo")
    );
    assert!(selected(&h, DEMO_ROW));
}

#[test]
fn a_github_pick_fills_the_url_and_needs_no_token() {
    let mut h = dark();
    click(&mut h, "Clone from a URL");
    // A token belongs to the host it was typed for.
    type_into(&mut h, REPO_URL, "https://gitlab.com/team/app.git");
    type_into(&mut h, TOKEN, "glpat_not_real");
    search(&mut h, &[LOCAL_BOX, GITHUB_BOX]);
    click(&mut h, NOTES_ROW);
    click(&mut h, GADGET_ROW);
    assert_eq!(value(&h, REPO_URL), "https://github.com/acme/gadgets.git");
    assert_eq!(value(&h, FOLDER), WS, "clones into Main's folder");
    h.get_by_label(&format!(
        "GitHub: acme/gadgets - clones into {WS}, reusing it if already there. Uses your GitHub CLI sign-in; no token needed here."
    ));
    assert!(!has(&h, TOKEN));
    h.get_by_label("Clone into");
    click(&mut h, "Spawn");
    h.get_by_label("Cloning\u{2026}");
    let calls = h.state().engine.asked.lock().expect("lock").clone();
    assert!(!calls.iter().any(|(p, _)| p == "/api/vault/put"));
    let body = calls
        .iter()
        .find(|(p, _)| p == "/api/fleet/spawn")
        .and_then(|(_, b)| b.clone())
        .expect("spawn");
    let body: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(body["repoUrl"], "https://github.com/acme/gadgets.git");
    assert_eq!(body.get("pat"), None);
}

#[test]
fn a_saved_token_listing_says_so() {
    let mut h = form("lucid-dark", WIDE, |e| {
        e.github = github_list("token", None);
    });
    search(&mut h, &[GITHUB_BOX]);
    h.get_by_label("ON GITHUB");
    click(&mut h, GADGET_ROW);
    h.get_by_label(&format!(
        "GitHub: acme/gadgets - clones into {WS}, reusing it if already there. Uses your saved GitHub token; no token needed here."
    ));
}

#[test]
fn a_slow_github_never_holds_the_local_list_back() {
    let mut h = form("lucid-dark", WIDE, |e| {
        e.hold = vec![GITHUB];
    });
    search(&mut h, &[LOCAL_BOX, GITHUB_BOX]);
    h.get_by_label("Asking GitHub through the GitHub CLI\u{2026}");
    h.get_by_label(DEMO_ROW);
    let held = std::mem::take(&mut *h.state().engine.held.lock().expect("lock"));
    for (path, reply) in held {
        reply(Ok(h.state().engine.answer(&path).expect("body")));
    }
    h.run();
    h.get_by_label(GADGET_ROW);

    let mut h = form("lucid-dark", WIDE, |e| {
        e.hold = vec![CHOICES];
    });
    search(&mut h, &[LOCAL_BOX]);
    h.get_by_label("Searching this machine\u{2026}");
}

#[test]
fn github_states_sign_in_error_and_refresh() {
    let mut h = form("lucid-dark", WIDE, |e| {
        e.github = github_list("none", None);
    });
    search(&mut h, &[GITHUB_BOX]);
    h.get_by_label("Sign in with the GitHub CLI (gh auth login) or save a GitHub token to list your repositories here.");
    assert!(!has(&h, "Fetch the list again"));

    for why in [
        "The GitHub CLI could not list your repositories.",
        "GitHub refused the saved token.",
    ] {
        let mut h = form("lucid-dark", WIDE, |e| {
            e.github = github_list("gh", Some(why));
        });
        search(&mut h, &[GITHUB_BOX]);
        h.get_by_label(why);
        h.state_mut().engine.github = github_list("gh", None);
        click(&mut h, "Fetch the list again");
        assert_eq!(asked(&h), [GITHUB, REFRESH]);
        h.get_by_label(GADGET_ROW);
    }
}

#[test]
fn without_a_vault_the_remember_box_is_off_and_says_why() {
    let mut h = form("lucid-dark", WIDE, |e| {
        e.vault = "locked";
    });
    click(&mut h, "Clone from a URL");
    type_into(&mut h, REPO_URL, URL);
    h.get_by_label("This build cannot store tokens - it will be used for this clone only");
    assert!(
        h.get_by_label("Remember this token")
            .accesskit_node()
            .is_disabled()
    );
}

/// Answers every held call of `h` with what the fake says now.
fn release(h: &mut Harness<'_, State>) {
    let held = std::mem::take(&mut *h.state().engine.held.lock().expect("lock"));
    for (path, reply) in held {
        reply(Ok(h.state().engine.answer(&path).expect("body")));
    }
    h.run();
}

#[test]
fn a_late_old_answer_never_erases_the_newer_one() {
    for (path, source, waiting, row) in [
        (
            CHOICES,
            LOCAL_BOX,
            "Searching this machine\u{2026}",
            DEMO_ROW,
        ),
        (
            GITHUB,
            GITHUB_BOX,
            "Asking GitHub through the GitHub CLI\u{2026}",
            GADGET_ROW,
        ),
    ] {
        let mut h = form("lucid-dark", WIDE, |e| e.hold = vec![path]);
        search(&mut h, &[source]);
        click(&mut h, "Search");
        let mut held = std::mem::take(&mut *h.state().engine.held.lock().expect("lock"));
        assert_eq!(held.len(), 2);
        // Both land between two frames, the newer first.
        let (p, newer) = held.pop().expect("newer");
        newer(Ok(h.state().engine.answer(&p).expect("body")));
        let (_, older) = held.pop().expect("older");
        older(Ok(r#"{"ok":false}"#.to_owned()));
        h.run();
        assert!(!has(&h, waiting), "{path} still waits");
        h.get_by_label(row);
    }
}

#[test]
fn a_local_pick_drops_the_typed_token() {
    let mut h = dark();
    click(&mut h, "Clone from a URL");
    type_into(&mut h, REPO_URL, URL);
    type_into(&mut h, TOKEN, "ghp_not_real");
    search(&mut h, &[LOCAL_BOX]);
    click(&mut h, DEMO_ROW);
    type_into(&mut h, REPO_URL, URL);
    assert_eq!(value(&h, TOKEN), "");
}

#[test]
fn a_pick_before_the_workspace_answered_follows_it() {
    let mut h = form("lucid-dark", WIDE, |e| e.hold = vec!["/api/workspace"]);
    search(&mut h, &[GITHUB_BOX]);
    click(&mut h, GADGET_ROW);
    release(&mut h);
    assert_eq!(value(&h, FOLDER), WS);
    h.get_by_label(&gh_note(WS));
    assert!(!has(&h, TOKEN));
}

#[test]
fn a_pick_clones_into_the_folder_main_has_now() {
    let mut h = dark();
    search(&mut h, &[GITHUB_BOX]);
    h.state_mut().engine.workspace = "/srv/other";
    click(&mut h, GADGET_ROW);
    assert_eq!(value(&h, FOLDER), "/srv/other");
    h.get_by_label(&gh_note("/srv/other"));
    // A folder the user types is theirs; a later answer leaves it.
    let mut h = form("lucid-dark", WIDE, |e| e.hold = vec!["/api/workspace"]);
    type_into(&mut h, FOLDER, "/mine");
    release(&mut h);
    assert_eq!(value(&h, FOLDER), "/mine");
}

fn gh_note(parent: &str) -> String {
    format!(
        "GitHub: acme/gadgets - clones into {parent}, reusing it if already there. Uses your GitHub CLI sign-in; no token needed here."
    )
}

#[test]
fn the_name_field_promises_nothing_on_hover() {
    let mut h = dark();
    h.get_by_label(NAME).scroll_to_me();
    h.run();
    h.get_by_label(NAME).hover();
    h.run_steps(8);
    assert!(h.query_by_label_contains("Blank names it").is_none());
}

#[test]
fn every_kind_of_local_row_says_what_it_is() {
    let row = |name: &str, source: &str, worktree: bool| {
        json!({"path": format!("/r/{name}"), "name": name, "source": source, "isGit": true,
               "branch": "main", "slug": "acme/x", "provider": "gitlab", "worktree": worktree})
    };
    let mut h = form("lucid-dark", WIDE, |e| {
        e.local = json!({"ok": true, "data": [
            row("a", "lane", false), row("b", "report", false), row("c", "nearby", false),
            row("d", "clone", false), row("e", "recent", true),
        ]});
    });
    search(&mut h, &[LOCAL_BOX]);
    for (name, src) in [
        ("a", "an agent works here"),
        ("b", "in reports"),
        ("c", "in the workspace"),
        ("d", "LUCID clone"),
        ("e", "worktree"),
    ] {
        h.get_by_label(&format!("{name}, {src}, main -> acme/x"));
    }
    let last = "e, worktree, main -> acme/x";
    h.get_by_label(last).scroll_to_me();
    h.run();
    h.get_by_label(last).hover();
    h.run_steps(8);
    h.get_by_label("/r/e\nBranch: main\nPushes to GitLab acme/x\nA git worktree");
}

#[test]
fn empty_lists_and_a_dead_engine_say_so() {
    let mut h = form("lucid-dark", WIDE, |e| {
        e.local = json!({"ok": true, "data": []});
        e.github = json!({"ok": true, "data": {"repos": [], "via": "gh"}}).to_string();
    });
    search(&mut h, &[LOCAL_BOX, GITHUB_BOX]);
    h.get_by_label("No repositories found next to the workspace");
    h.get_by_label("Every GitHub repository you have is already on this machine");

    let mut h = form("lucid-dark", WIDE, |e| e.github = "garbage".to_owned());
    search(&mut h, &[GITHUB_BOX]);
    h.get_by_label("The engine did not answer.");
}

/// One still per state, per theme and size.
fn stills(row: &str, tune: impl Fn(&mut Fake), drive: impl Fn(&mut Harness<'_, State>)) {
    let mut results = SnapshotResults::new();
    for theme_id in ["lucid-dark", "lucid-light"] {
        for (tag, size) in [("wide", WIDE), ("narrow", NARROW)] {
            let name = format!("WORKSPACE-{row}-after-{theme_id}-{tag}");
            let mut h = form(theme_id, size, &tune);
            drive(&mut h);
            h.get_by_label("LUCID Fleet").hover();
            h.run();
            let out = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/parity/evidence");
            h.snapshot_options(&name, &SnapshotOptions::new().output_path(out));
            let report = audit_harness(&h);
            assert!(report.is_clean(), "{name}: {report:?}");
            results.extend_harness(&mut h);
        }
    }
}

fn show(h: &mut Harness<'_, State>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    h.run();
}

#[test]
fn still_both_lists() {
    stills(
        "357",
        |_| {},
        |h| {
            search(h, &[LOCAL_BOX, GITHUB_BOX]);
            show(h, "Model");
        },
    );
}

#[test]
fn still_sign_in() {
    stills(
        "360",
        |e| {
            e.github = github_list("none", None);
        },
        |h| {
            search(h, &[LOCAL_BOX, GITHUB_BOX]);
            show(h, "Model");
        },
    );
}

#[test]
fn still_github_pick() {
    stills(
        "432",
        |_| {},
        |h| {
            search(h, &[GITHUB_BOX]);
            click(h, GADGET_ROW);
            show(h, "Model");
        },
    );
}

/// The whole repo hint, the Clone into label, the token and the Remember box.
#[test]
fn still_url_hint_wraps() {
    stills(
        "310",
        |e| {
            e.vault = "locked";
        },
        |h| {
            click(h, "Clone from a URL");
            type_into(h, REPO_URL, URL);
            show(h, "Clone into");
        },
    );
}

#[test]
fn still_bad_url() {
    stills(
        "312",
        |_| {},
        |h| {
            click(h, "Clone from a URL");
            type_into(h, REPO_URL, "widgets");
            click(h, "Spawn");
            show(h, "Model");
        },
    );
}

#[test]
fn still_filtered() {
    stills(
        "425",
        |_| {},
        |h| {
            search(h, &[LOCAL_BOX, GITHUB_BOX]);
            type_into(h, FILTER, "gadget");
            show(h, "Search");
        },
    );
}

#[test]
fn still_nothing_nearby() {
    stills(
        "427",
        |e| {
            e.local = json!({"ok": true, "data": []});
        },
        |h| {
            search(h, &[LOCAL_BOX]);
            show(h, "Model");
        },
    );
}

#[test]
fn still_github_error() {
    stills(
        "429",
        |e| {
            e.github = github_list(
                "gh",
                Some("The GitHub CLI could not list your repositories."),
            );
        },
        |h| {
            search(h, &[GITHUB_BOX]);
            show(h, "Model");
        },
    );
}

#[test]
fn still_local_pick() {
    stills(
        "431",
        |_| {},
        |h| {
            search(h, &[LOCAL_BOX]);
            click(h, DEMO_ROW);
            show(h, "Search");
        },
    );
}

#[test]
fn still_cloning() {
    stills(
        "317",
        |_| {},
        |h| {
            search(h, &[GITHUB_BOX]);
            click(h, GADGET_ROW);
            click(h, "Spawn");
            show(h, "Cloning\u{2026}");
        },
    );
}

#[test]
fn still_token_not_saved() {
    stills(
        "316",
        |e| {
            e.put = r#"{"ok":false,"error":"the secret was not stored: disk full"}"#;
            e.spawn = Some(
                r#"{"ok":true,"data":{"ok":false,"reason":"git clone failed: authentication failed"}}"#,
            );
        },
        |h| {
            click(h, "Clone from a URL");
            type_into(h, REPO_URL, URL);
            type_into(h, TOKEN, "ghp_not_real");
            click(h, "Spawn");
            show(h, "Model");
        },
    );
}
