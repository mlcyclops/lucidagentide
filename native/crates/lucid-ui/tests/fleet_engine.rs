// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Fleet against the real engine and the real omp with a scripted model, worked as a user does: by the
//! names in the accessibility tree and by keys. `bun tools/fleet_engine_check.ts` starts both and runs this;
//! alone it has no engine to talk to, so it is ignored.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, thread};

use base64::Engine as _;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use lucid_ui::areas::AreaId;
use lucid_ui::engine::ApiEngine;
use lucid_ui::shell::Shell;

const PROMPT: &str = "Prompt this agent";
const STOPPED: &str = "Agent stopped. Respawn revives it in place with its memory.";

fn var(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} is set by tools/fleet_engine_check.ts"))
}

/// The first prompt: the scripted model makes one of these calls after the other, across prompts.
fn script(commands: &[&str]) -> String {
    let steps: Vec<_> = commands
        .iter()
        .map(|c| serde_json::json!(["bash", { "command": c, "i": "Probing" }]))
        .collect();
    let json = serde_json::Value::from(steps).to_string();
    let code = base64::engine::general_purpose::STANDARD.encode(json);
    format!("SCRIPT:{code}")
}

struct Window {
    h: Harness<'static, Shell>,
    shots: PathBuf,
    at: Instant,
}

impl Window {
    /// Steps the window in real time until `done`; a picture and the names on screen when it never is.
    fn until(&mut self, what: &str, secs: u64, done: impl Fn(&Harness<'static, Shell>) -> bool) {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            self.h.step();
            if done(&self.h) {
                #[expect(clippy::print_stdout, reason = "the log of a run by hand")]
                {
                    println!("{:6.1} s  {what}", self.at.elapsed().as_secs_f32());
                }
                return;
            }
            if Instant::now() > end {
                self.shot("failed");
                let names: Vec<String> = self
                    .h
                    .query_all_by(|n| n.label().is_some() || n.value().is_some())
                    .filter_map(|n| {
                        let n = n.accesskit_node();
                        n.label().or_else(|| n.value())
                    })
                    .collect();
                panic!("not within {secs} s: {what}\n{}", names.join("\n"));
            }
            thread::sleep(Duration::from_millis(40));
        }
    }

    fn sees(&mut self, label: &str, secs: u64) {
        self.until(label, secs, |h| {
            h.query_all_by_label(label).next().is_some()
        });
    }

    fn press(&mut self, label: &str) {
        self.sees(label, 20);
        // What just came up takes no press yet.
        self.h.run_steps(40);
        self.h
            .query_all_by_label(label)
            .next()
            .expect("seen above")
            .click();
        self.h.run_steps(3);
    }

    /// Escape, once what just came up takes a key.
    fn escape(&mut self) {
        self.h.run_steps(40);
        self.h.key_press(egui::Key::Escape);
        self.h.run_steps(3);
    }

    /// Presses the button whose name begins with `start`.
    fn press_first(&mut self, start: &str) {
        let begins = |n: &egui_kittest::Node<'_>| {
            n.accesskit_node()
                .label()
                .is_some_and(|l| l.starts_with(start))
        };
        self.until(start, 20, |h| h.query_all_by(|_| true).any(|n| begins(&n)));
        self.h.run_steps(40);
        self.h
            .query_all_by(|_| true)
            .find(begins)
            .expect("seen above")
            .click();
        self.h.run_steps(3);
    }

    fn write(&mut self, label: &str, text: &str) {
        let field = |n: &egui_kittest::Node<'_>| n.accesskit_node().role() != Role::Label;
        self.h
            .query_all_by_label(label)
            .find(field)
            .unwrap_or_else(|| panic!("no field {label}"))
            .focus();
        self.h.run_steps(2);
        self.h
            .query_all_by_label(label)
            .find(field)
            .expect("seen above")
            .type_text(text);
        self.h.run_steps(2);
    }

    fn send(&mut self, prompt: &str) {
        self.write(PROMPT, prompt);
        self.h.key_press(egui::Key::Enter);
        self.h.run_steps(3);
    }

    fn shot(&mut self, name: &str) {
        let file = self.shots.join(format!("{name}.png"));
        self.h
            .render()
            .expect("a picture")
            .save(file)
            .expect("saved");
    }
}

#[test]
#[ignore = "driven by tools/fleet_engine_check.ts"]
fn an_agent_is_started_watched_answered_stopped_and_brought_back() {
    let port = var("LUCID_FLEET_ENGINE_PORT").parse().expect("a port");
    let client = lucid_api::Client::new(port, var("LUCID_FLEET_ENGINE_TOKEN")).expect("a client");
    let engine = ApiEngine::new(client, Arc::new(|| {})).expect("an engine");
    engine.mark_up();
    let workspace = var("LUCID_FLEET_ENGINE_WORKSPACE");
    let made = |name: &str| Path::new(&workspace).join(name).exists();

    let mut shell = Shell::new(Box::new(engine));
    shell.set_theme("lucid-dark");
    let nav = shell.nav().open(AreaId::Fleet);
    shell.set_nav(nav);
    let h = Harness::builder()
        .with_size([1320.0, 860.0])
        .build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    let mut w = Window {
        h,
        shots: var("LUCID_FLEET_ENGINE_SHOTS").into(),
        at: Instant::now(),
    };

    // The first start's questions, in a home of its own.
    w.until("the role question", 30, |h| {
        h.query_all_by_label_contains("what's your role?")
            .next()
            .is_some()
    });
    w.escape();
    w.sees("Set your work email (optional)", 20);
    w.escape();
    w.press_first("No - standard use");
    w.press_first("I'll do it later");

    // Start.
    w.press("+ Agent");
    w.write("A name for this agent", "Probe");
    w.until("the form is ready", 60, |h| {
        h.query_all_by_label("Spawn")
            .any(|n| !n.accesskit_node().is_disabled())
    });
    w.press("Spawn");
    w.sees(PROMPT, 60);
    w.until("the agent is ready", 90, |h| {
        h.query_all_by_label("No output yet - prompt this agent below.")
            .next()
            .is_some()
    });
    w.shot("1-started");

    // Watch and answer: allowed, the command runs; refused, it does not.
    let prompt = script(&[
        "touch allowed.txt && echo made",
        "touch refused.txt && echo made",
        "sleep 5 && touch late.txt",
        "touch again.txt && echo made",
    ]);
    w.send(&prompt);
    w.sees("touch allowed.txt && echo made", 60);
    w.h.run_steps(10);
    w.shot("2-asks");
    assert_eq!(
        w.h.query_all_by_label(&prompt).count(),
        1,
        "the prompt shows once while its turn runs"
    );
    w.press("Allow");
    w.until("the allowed command runs", 60, |_| made("allowed.txt"));
    w.sees("touch refused.txt && echo made", 60);
    w.press("\u{d7} Deny");
    w.sees("sleep 5 && touch late.txt", 60);
    w.shot("3-asks-again");
    assert!(!made("refused.txt"), "the refused command did not run");

    // Stop the turn while its command runs.
    w.press("Allow");
    w.press("\u{d7} Cancel");
    w.until("the turn stops", 20, |h| {
        h.query_all_by_label("\u{d7} Cancel").next().is_none()
    });
    w.shot("4-stopped-turn");

    // Its result.
    w.press("Review and commit this agent's changes");
    w.sees("allowed.txt", 30);
    w.shot("5-review");
    w.h.key_press(egui::Key::Escape);
    w.h.run_steps(3);

    // Stop the agent, bring it back, and it works again.
    w.press_first("Stop the agent.");
    w.sees(STOPPED, 30);
    w.shot("6-stopped");
    w.press("Respawn");
    w.until("the agent is back", 90, |h| {
        h.query_all_by_label(STOPPED).next().is_none()
    });
    w.send("go on");
    w.sees("touch again.txt && echo made", 60);
    w.press("Allow");
    w.until("the agent works again", 60, |_| made("again.txt"));
    w.shot("7-back");
    assert!(!made("late.txt"), "the stopped command never got there");

    // Remove it: the first press stops, the second takes the card away.
    w.press_first("Stop the agent.");
    w.press_first("Dismiss");
    w.until("the card is gone", 30, |h| {
        h.query_all_by_label("Probe").next().is_none()
    });
    w.shot("8-removed");
}
