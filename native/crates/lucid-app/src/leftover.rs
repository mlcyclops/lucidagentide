// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The dialog for a lock of Electron's in the data folder (`docs/parity/common-lock.md`, "The button"). While it is
//! up, the engine is not started. It offers **Clean up and start** only for a lock whose holder is surely gone.

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Align, Layout, RichText};
use lucid_base::leftover_lock::{self, Holder, Leftover, Refusal};
use lucid_ui::shell::bare_titlebar;

/// What the user chose, when the dialog is done with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The way is clear: the app starts.
    Start,
    /// Close the app.
    Quit,
}

/// The dialog, and the engine's start waiting for it.
pub(crate) struct Gate {
    found: Leftover,
    product: &'static str,
    /// Why the click did not start the app.
    refused: Option<String>,
    open: Sender<()>,
}

impl Gate {
    /// The gate for the lock in `folder`, or `None` when there is none, which on Windows is always. The receiver
    /// gets a message when the app may start, and closes without one when it may not.
    pub(crate) fn find(folder: &Path, product: &'static str) -> Option<(Self, Receiver<()>)> {
        let found = leftover_lock::find(folder)?;
        let (open, may_start) = mpsc::channel();
        let gate = Self {
            found,
            product,
            refused: None,
            open,
        };
        Some((gate, may_start))
    }

    fn offers_the_button(&self) -> bool {
        self.refused.is_none() && matches!(self.found.holder(), Holder::Gone { .. })
    }

    fn paths(&self) -> String {
        let all: Vec<String> = self
            .found
            .files()
            .map(|p| p.display().to_string())
            .collect();
        all.join("\n")
    }

    /// The heading, the words before the paths and the words after them.
    fn words(&self) -> (String, String, &'static str) {
        let p = self.product;
        let not_started = format!("{p} was not started");
        if let Some(why) = &self.refused {
            return (not_started, why.clone(), "");
        }
        match self.found.holder() {
            Holder::Gone { pid } => (
                format!("{p} did not end properly last time"),
                format!(
                    "It left a lock behind, and {p} does not start while the lock is there. The program that made it \
                     (process {pid} on this computer) is gone.\n\nClean up and start removes these files:"
                ),
                "No conversation and no setting is touched.",
            ),
            Holder::Running { pid } => (
                not_started,
                format!(
                    "{p} is already open: process {pid} on this computer holds its lock. Close that {p}, or end \
                     process {pid} in the task manager, and then start {p} once more. The lock:"
                ),
                "",
            ),
            Holder::OtherMachine { host, pid } => (
                not_started,
                format!(
                    "The computer {host} holds the lock (process {pid} there). {p} never removes the lock of another \
                     computer. Quit {p} on {host}, and then start it once more. If you know that no {p} runs there, \
                     or that {host} is an old name of this computer, delete these files yourself:"
                ),
                "",
            ),
            Holder::Unknown { pid, why } => {
                let who = pid.map_or_else(
                    || "a program that cannot be named".to_owned(),
                    |pid| {
                        format!(
                            "process {pid} on this computer, or a program that took over from it,"
                        )
                    },
                );
                (
                    not_started,
                    format!(
                        "{p} cannot tell whether {who} still holds its lock: {why}. Make sure that no {p} is open, \
                         and then delete these files yourself:"
                    ),
                    "",
                )
            }
        }
    }

    /// Removes the lock and lets the engine start, or says why not.
    fn clean(&mut self) -> Option<Choice> {
        self.refused = match self.found.clean() {
            Ok(()) => {
                // Nobody is waiting only when the app is closing.
                let _ = self.open.send(());
                return Some(Choice::Start);
            }
            Err(Refusal::Faster) => Some(format!(
                "Another program was faster: the lock changed after it was checked. Start {} once more.",
                self.product
            )),
            Err(Refusal::Failed(path, e)) => Some(format!(
                "The file {} could not be removed: {e}. Delete it yourself, and then start {} once more.",
                path.display(),
                self.product
            )),
        };
        None
    }

    /// One frame of the window while the dialog is up: the title bar, which the window has no other of, and the words.
    pub(crate) fn show(&mut self, ui: &mut egui::Ui, theme_id: &str) -> Option<Choice> {
        bare_titlebar(ui, theme_id);
        egui::CentralPanel::default()
            .show(ui, |ui| self.body(ui))
            .inner
    }

    fn body(&mut self, ui: &mut egui::Ui) -> Option<Choice> {
        let (heading, before, after) = self.words();
        let paths = if self.refused.is_some() {
            String::new()
        } else {
            self.paths()
        };
        let mut choice = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.set_max_width(640.0);
                ui.add_space((ui.ctx().content_rect().height() / 2.0 - 180.0).max(0.0));
                ui.heading(RichText::new(heading).strong());
                ui.add_space(12.0);
                ui.label(before);
                if !paths.is_empty() {
                    ui.add_space(8.0);
                    ui.monospace(paths);
                }
                if !after.is_empty() {
                    ui.add_space(8.0);
                    ui.label(after);
                }
                ui.add_space(16.0);
                if self.offers_the_button() {
                    if ui.button("Clean up and start").clicked() {
                        choice = self.clean();
                    }
                    ui.add_space(8.0);
                }
                if ui.button("Quit").clicked() {
                    choice = Some(Choice::Quit);
                }
            });
        });
        choice
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;

    use eframe::egui::Vec2;
    use egui_kittest::kittest::Queryable as _;
    use egui_kittest::{Harness, SnapshotOptions};
    use lucid_ui::shell::{MIN_SIZE, START_SIZE};

    use super::*;

    /// A data folder with a lock left by a process that is gone.
    fn left_over(name: &str, target_of: impl FnOnce(&str) -> String) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucid-app-lock-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("temp dir");
        let host = std::process::Command::new("uname")
            .arg("-n")
            .output()
            .expect("uname");
        let host = String::from_utf8(host.stdout).expect("host name");
        symlink("123456", d.join("SingletonCookie")).expect("cookie");
        symlink(d.join("socket"), d.join("SingletonSocket")).expect("socket");
        symlink(target_of(host.trim()), d.join("SingletonLock")).expect("lock");
        d
    }

    /// No system gives a process this number.
    fn gone(host: &str) -> String {
        format!("{host}-2147483646")
    }

    type Shown = (Gate, Option<Choice>);

    fn open(folder: &Path, size: [f32; 2]) -> (Harness<'static, Shown>, Receiver<()>) {
        let (gate, may_start) = Gate::find(folder, "LUCID").expect("a lock");
        let mut h = Harness::builder()
            .with_size(Vec2::from(size))
            .with_step_dt(0.0)
            .build_ui_state(
                |ui, (gate, chosen): &mut Shown| {
                    if let Some(c) = gate.show(ui, "lucid-dark") {
                        *chosen = Some(c);
                    }
                },
                (gate, None),
            );
        h.run_steps(2);
        (h, may_start)
    }

    fn text(h: &Harness<'static, Shown>, part: &str) -> bool {
        h.query_all_by_label_contains(part).count() > 0
    }

    #[test]
    fn the_button_removes_the_named_files_and_lets_the_app_start() {
        for (width, size) in [("wide", START_SIZE), ("narrow", MIN_SIZE)] {
            let d = left_over(width, gone);
            let (mut h, may_start) = open(&d, size);
            assert!(text(&h, "did not end properly"));
            assert!(text(&h, "No conversation and no setting is touched."));
            for name in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
                assert!(text(&h, &d.join(name).display().to_string()), "{name}");
            }
            let report = lucid_ui_kit::audit::audit_harness(&h);
            assert!(report.is_clean(), "{width}: {report:?}");
            assert_eq!(may_start.try_recv(), Err(mpsc::TryRecvError::Empty));
            h.get_by_label("Clean up and start").click();
            h.run_steps(2);
            assert_eq!(h.state().1, Some(Choice::Start));
            assert_eq!(may_start.try_recv(), Ok(()));
            assert_eq!(std::fs::read_dir(&d).expect("list").count(), 0);
            std::fs::remove_dir_all(d).expect("cleanup");
        }
    }

    #[test]
    fn a_lock_that_is_held_gets_no_button() {
        let me = std::process::id();
        let cases = [
            (
                "running",
                format!("HOST-{me}"),
                format!("process {me} on this computer holds its lock"),
            ),
            (
                "other",
                "the-other-box-42".to_owned(),
                "The computer the-other-box holds the lock (process 42 there)".to_owned(),
            ),
            (
                "unknown",
                "nonsense".to_owned(),
                "cannot tell whether".to_owned(),
            ),
        ];
        for (name, target, words) in cases {
            let d = left_over(name, |host| target.replace("HOST", host));
            let (mut h, may_start) = open(&d, MIN_SIZE);
            assert!(text(&h, &words), "{name}");
            assert!(text(&h, &d.join("SingletonLock").display().to_string()));
            assert_eq!(
                h.query_all_by_label("Clean up and start").count(),
                0,
                "{name}"
            );
            let report = lucid_ui_kit::audit::audit_harness(&h);
            assert!(report.is_clean(), "{name}: {report:?}");
            h.get_by_label("Quit").click();
            h.run_steps(2);
            assert_eq!(h.state().1, Some(Choice::Quit), "{name}");
            drop(h);
            assert_eq!(
                may_start.recv(),
                Err(mpsc::RecvError),
                "{name}: never starts"
            );
            assert_eq!(std::fs::read_dir(&d).expect("list").count(), 3, "{name}");
            std::fs::remove_dir_all(d).expect("cleanup");
        }
    }

    #[test]
    fn when_another_program_was_faster_the_app_does_not_start() {
        let d = left_over("faster", gone);
        let (mut h, may_start) = open(&d, START_SIZE);
        std::fs::remove_file(d.join("SingletonLock")).expect("the other one");
        h.get_by_label("Clean up and start").click();
        h.run_steps(2);
        assert_eq!(h.state().1, None);
        assert!(text(&h, "Another program was faster"));
        assert_eq!(h.query_all_by_label("Clean up and start").count(), 0);
        assert_eq!(may_start.try_recv(), Err(mpsc::TryRecvError::Empty));
        std::fs::remove_dir_all(d).expect("cleanup");
    }

    /// The picture of the dialog, for a machine that can render:
    /// `UPDATE_SNAPSHOTS=1 cargo test -p lucid-app --locked -- --ignored picture_of_the_left_over_lock_dialog`
    /// writes `docs/parity/evidence/ENGINE-left-over-lock.png`.
    #[test]
    #[ignore = "renders: run it on a machine with a graphics device"]
    fn picture_of_the_left_over_lock_dialog() {
        let d = left_over("picture", gone);
        let (mut h, _may_start) = open(&d, START_SIZE);
        h.snapshot_options(
            "ENGINE-left-over-lock",
            &SnapshotOptions::new().output_path(crate::screens::EVIDENCE),
        );
        std::fs::remove_dir_all(d).expect("cleanup");
    }
}
