// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agents rail's Take over decisions and wording (`desktop/renderer/agent_activate.ts`) and
//! the busy confirm sheet (`askTakeover` in `desktop/renderer/app.ts`).
//!
//! Order matters for a takeover: Main switches folder before the lane resuming its session
//! starts, so one session is never loaded by two engine processes at once.

use std::fmt::Write as _;

use egui::{Frame, Key, Label, Margin, RichText, Ui, vec2};
use lucid_ui_kit::theme::Palette;

/// What Main is doing when Take over is chosen (`MainView`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainView {
    /// Main's folder, `None` when it has none.
    pub folder: Option<String>,
    /// A turn is running.
    pub busy: bool,
    /// Main's session id, if any.
    pub session_id: Option<String>,
    /// The session holds a conversation worth keeping.
    pub has_work: bool,
    /// The prompt of the turn running now ("" when unknown).
    pub prompt: String,
}

/// The busy confirm's answers (`BusyChoice`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BusyChoice {
    /// "Move it now": stop the turn and continue in a lane.
    Now,
    /// "After this turn": hand off when the turn ends.
    After,
    /// "Stay here": change nothing.
    Stay,
}

/// One step of a takeover, run in order (`TakeoverStep`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TakeoverStep {
    /// End Main's turn and wait until the engine reports it idle.
    StopMain,
    /// Main restarts in the Agent's folder.
    SwitchMain,
    /// A Fleet lane in Main's old folder resuming Main's old session.
    SpawnLane,
    /// The interrupted prompt staged on that lane.
    StagePrompt,
    /// Focus the main composer's input.
    Focus,
}

/// What Take over does (`TakeoverPlan`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TakeoverPlan {
    /// Run these steps in order.
    Steps(Vec<TakeoverStep>),
    /// Main is busy: show the confirm.
    Ask,
    /// "After this turn": wait for the turn to end, then plan again.
    Queue,
    /// "Stay here".
    None,
}

/// `folderKey`: one separator, no trailing separator, a Windows drive path case-folded.
pub fn folder_key(path: &str) -> String {
    let mut p = path.trim().replace('\\', "/");
    let drive_root = |s: &str| {
        let b = s.as_bytes();
        b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/'
    };
    while p.len() > 1 && p.ends_with('/') && !drive_root(&p) {
        p.pop();
    }
    let b = p.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        // PORT-QUIRK: JS `toLowerCase` folds the whole path, not only the drive letter.
        p.to_lowercase()
    } else {
        p
    }
}

/// `sameFolder`: both present and equal by [`folder_key`].
pub fn same_folder(a: Option<&str>, b: Option<&str>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() && folder_key(a) == folder_key(b))
}

/// `folderName`: the folder's last segment, for messages.
pub fn folder_name(path: &str) -> &str {
    let t = path.trim().trim_end_matches(['/', '\\']);
    t.rsplit(['/', '\\'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.trim())
}

/// `planTakeover`: what Take over does for this Main and folder. `choice` is the confirm's
/// answer, `None` before it is asked.
pub fn plan_takeover(main: &MainView, folder: &str, choice: Option<BusyChoice>) -> TakeoverPlan {
    use TakeoverStep::{Focus, SpawnLane, StagePrompt, StopMain, SwitchMain};
    if same_folder(main.folder.as_deref(), Some(folder)) {
        return TakeoverPlan::Steps(vec![Focus]);
    }
    let keep = main.session_id.as_deref().is_some_and(|s| !s.is_empty()) && main.has_work;
    if !main.busy {
        return TakeoverPlan::Steps(if keep {
            vec![SwitchMain, SpawnLane, Focus]
        } else {
            vec![SwitchMain, Focus]
        });
    }
    match choice {
        None => TakeoverPlan::Ask,
        Some(BusyChoice::Stay) => TakeoverPlan::None,
        Some(BusyChoice::After) => TakeoverPlan::Queue,
        Some(BusyChoice::Now) => {
            let mut s = vec![StopMain, SwitchMain, SpawnLane];
            if !main.prompt.trim().is_empty() {
                s.push(StagePrompt);
            }
            s.push(Focus);
            TakeoverPlan::Steps(s)
        }
    }
}

/// `takeoverQueue`: the one handoff queued by "After this turn"; a newer one replaces it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeoverQueue<T> {
    job: Option<T>,
}

impl<T> Default for TakeoverQueue<T> {
    fn default() -> Self {
        Self { job: None }
    }
}

impl<T> TakeoverQueue<T> {
    /// The queued job.
    pub fn pending(&self) -> Option<&T> {
        self.job.as_ref()
    }
    /// Queues `job`; returns the job it replaced.
    pub fn queue(&mut self, job: T) -> Option<T> {
        self.job.replace(job)
    }
    /// Drops the queued job; returns it.
    pub fn cancel(&mut self) -> Option<T> {
        self.job.take()
    }
    /// Main's turn ended: hands the job over once, and only while Main is idle.
    #[expect(
        clippy::fn_params_excessive_bools,
        reason = "mirrors `onTurnEnd(mainBusy)` in agent_activate.ts"
    )]
    pub fn on_turn_end(&mut self, main_busy: bool) -> Option<T> {
        if main_busy { None } else { self.job.take() }
    }
}

/// `reasonText`: the engine's refusal as a clause, never empty.
pub fn reason_text(reason: Option<&str>) -> String {
    let r = reason
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let r = r.trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if r.is_empty() {
        "the engine did not answer".to_owned()
    } else {
        r.to_owned()
    }
}

/// `startFailure` (FLEET-499).
pub fn start_failure(reason: Option<&str>) -> String {
    format!("The agent could not start: {}.", reason_text(reason))
}

/// `worldMissing` (FLEET-500).
pub fn world_missing(lane: &str) -> String {
    format!(
        "{lane} started in the Fleet, but Agent Worlds did not show it within 45 seconds. Open it from the Fleet dock."
    )
}

/// `STOP_FAILED` (FLEET-492).
pub const STOP_FAILED: &str =
    "Main did not stop its turn, so nothing moved. Try again, or choose After this turn.";

/// FLEET-495: a second Take over while one runs.
pub const ALREADY_MOVING: &str = "A takeover is already moving Main. Try again in a moment.";

/// FLEET-490: the queued handoff failed.
pub const HANDOFF_DID_NOT_FINISH: &str = "The handoff did not finish";

/// `switchFailure` (FLEET-493).
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "mirrors `switchFailure(toName, promptBack)` in agent_activate.ts"
)]
pub fn switch_failure(to: &str, prompt_back: bool) -> String {
    format!(
        "Main could not open {to}, so it stayed where it was with its session.{}",
        if prompt_back {
            " The stopped prompt is back in the composer."
        } else {
            ""
        }
    )
}

/// `handoffFailure` (FLEET-494).
pub fn handoff_failure(from: &str, to: &str, reason: Option<&str>) -> String {
    format!(
        "Main now works in {to}, but your session from {from} could not start in a Fleet lane: {}. It is safe in Sessions history.",
        reason_text(reason)
    )
}

/// `handoffToast` (FLEET-491): title and description. `staged`: `Some(false)` when the
/// interrupted prompt could not be staged on the lane.
pub fn handoff_toast(
    from: &str,
    to: &str,
    lane: &str,
    staged: Option<bool>,
    stage_reason: Option<&str>,
) -> (String, String) {
    let mut desc = format!("Your work on {from} continues in Fleet lane {lane}.");
    if staged == Some(false) {
        let _ = write!(
            desc,
            " The interrupted prompt was not staged there ({}); prompt the lane to go on.",
            reason_text(stage_reason)
        );
    }
    (format!("Main is on {to}"), desc)
}

/// `pendingCopy` (FLEET-488): title and description.
pub fn pending_copy(to: &str) -> (&'static str, String) {
    (
        "Handoff after this turn",
        format!("When Main's turn ends, its session moves to a Fleet lane and Main opens {to}."),
    )
}

/// `takeoverSheetCopy` (FLEET-484).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetCopy {
    /// Heading.
    pub title: &'static str,
    /// What happens.
    pub body: String,
    /// The hint under "After this turn".
    pub after_hint: String,
    /// The hint under "Move it now".
    pub now_hint: &'static str,
}

/// `takeoverSheetCopy`.
pub fn sheet_copy(from: &str, to: &str) -> SheetCopy {
    SheetCopy {
        title: "Main is still working",
        body: format!(
            "Main has a turn running in {from}. Its work moves to a Fleet lane before Main opens {to}. Choose when."
        ),
        after_hint: format!(
            "Main finishes, then its session continues in a Fleet lane and Main opens {to}."
        ),
        now_hint: "Stops the turn here and sends your prompt again in a Fleet lane, so the work goes on there.",
    }
}

/// Draws the busy confirm docked above the composer (FLEET-484..487). "After this turn" takes
/// focus on the first frame, so Enter picks it; Esc answers "Stay here".
pub fn busy_sheet(ui: &mut Ui, p: &Palette, from: &str, to: &str) -> Option<BusyChoice> {
    let copy = sheet_copy(from, to);
    let col = |t: &str| p.color(t).unwrap_or_default();
    let mut out = None;
    // Focus moves to "After this turn" once per showing, whatever held it (app.ts askTakeover).
    let focused_once = ui.make_persistent_id("takeover-sheet-focused");
    if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        out = Some(BusyChoice::Stay);
    }
    Frame::new()
        .fill(col("bg-2"))
        .stroke(egui::Stroke::new(1.0, col("line")))
        .corner_radius(10)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            ui.add(Label::new(RichText::new(copy.title).strong().size(14.0)).truncate());
            ui.add(Label::new(RichText::new(&copy.body).color(col("txt-2"))).wrap());
            let choice = |ui: &mut Ui, label: &str, hint: &str, first: bool| {
                ui.horizontal(|ui| {
                    let b = ui.add(egui::Button::new(label).min_size(vec2(120.0, 26.0)));
                    if first && !ui.data(|d| d.get_temp::<bool>(focused_once).unwrap_or(false)) {
                        b.request_focus();
                        ui.data_mut(|d| d.insert_temp(focused_once, true));
                    }
                    ui.add(
                        Label::new(RichText::new(hint).size(11.5).color(col("txt-3"))).truncate(),
                    );
                    b.clicked()
                })
                .inner
            };
            if choice(ui, "After this turn", &copy.after_hint, true) {
                out = Some(BusyChoice::After);
            }
            if choice(ui, "Move it now", copy.now_hint, false) {
                out = Some(BusyChoice::Now);
            }
            ui.horizontal(|ui| {
                if ui.button("Stay here").clicked() {
                    out = Some(BusyChoice::Stay);
                }
            });
        });
    if out.is_some() {
        ui.data_mut(|d| d.remove::<bool>(focused_once));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::TakeoverStep::*;
    use super::*;

    #[expect(clippy::fn_params_excessive_bools, reason = "a test row builder")]
    fn main(folder: &str, busy: bool, work: bool, prompt: &str) -> MainView {
        MainView {
            folder: Some(folder.into()),
            busy,
            session_id: Some("s1".into()),
            has_work: work,
            prompt: prompt.into(),
        }
    }

    #[test]
    fn plan_like_ts() {
        let m = main("/a", false, true, "");
        assert_eq!(
            plan_takeover(&m, "/a/", None),
            TakeoverPlan::Steps(vec![Focus])
        );
        assert_eq!(
            plan_takeover(&m, "/b", None),
            TakeoverPlan::Steps(vec![SwitchMain, SpawnLane, Focus])
        );
        let fresh = main("/a", false, false, "");
        assert_eq!(
            plan_takeover(&fresh, "/b", None),
            TakeoverPlan::Steps(vec![SwitchMain, Focus])
        );
        let busy = main("/a", true, true, "fix it");
        assert_eq!(
            plan_takeover(&busy, "/a", None),
            TakeoverPlan::Steps(vec![Focus])
        );
        assert_eq!(plan_takeover(&busy, "/b", None), TakeoverPlan::Ask);
        assert_eq!(
            plan_takeover(&busy, "/b", Some(BusyChoice::Stay)),
            TakeoverPlan::None
        );
        assert_eq!(
            plan_takeover(&busy, "/b", Some(BusyChoice::After)),
            TakeoverPlan::Queue
        );
        assert_eq!(
            plan_takeover(&busy, "/b", Some(BusyChoice::Now)),
            TakeoverPlan::Steps(vec![StopMain, SwitchMain, SpawnLane, StagePrompt, Focus])
        );
        let silent = main("/a", true, true, "  ");
        assert_eq!(
            plan_takeover(&silent, "/b", Some(BusyChoice::Now)),
            TakeoverPlan::Steps(vec![StopMain, SwitchMain, SpawnLane, Focus])
        );
        let none = MainView {
            folder: None,
            ..main("", false, false, "")
        };
        assert_eq!(
            plan_takeover(&none, "/b", None),
            TakeoverPlan::Steps(vec![SwitchMain, Focus])
        );
    }

    #[test]
    fn queue_hands_over_once_when_idle() {
        let mut q = TakeoverQueue::default();
        assert_eq!(q.queue(1), None);
        assert_eq!(q.queue(2), Some(1));
        assert_eq!(q.on_turn_end(true), None);
        assert_eq!(q.pending(), Some(&2));
        assert_eq!(q.on_turn_end(false), Some(2));
        assert_eq!(q.on_turn_end(false), None);
        q.queue(3);
        assert_eq!(q.cancel(), Some(3));
        assert_eq!(q.pending(), None);
    }

    #[test]
    fn wording_like_ts() {
        assert_eq!(reason_text(Some("  folder   gone.. ")), "folder gone");
        assert_eq!(reason_text(None), "the engine did not answer");
        assert_eq!(
            start_failure(Some("")),
            "The agent could not start: the engine did not answer."
        );
        assert_eq!(
            switch_failure("api", true),
            "Main could not open api, so it stayed where it was with its session. The stopped prompt is back in the composer."
        );
        assert_eq!(
            handoff_toast("web", "api", "web-2", Some(false), None).1,
            "Your work on web continues in Fleet lane web-2. The interrupted prompt was not staged there (the engine did not answer); prompt the lane to go on."
        );
        assert_eq!(
            handoff_toast("web", "api", "w", None, None).0,
            "Main is on api"
        );
        assert!(
            handoff_failure("a", "b", Some("busy"))
                .ends_with("Fleet lane: busy. It is safe in Sessions history.")
        );
    }

    #[test]
    fn folder_keys_match_golden() {
        let g: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../fixtures/lucid-ui/fleet/activate/golden.json"
        ))
        .expect("golden");
        for k in g["keys"].as_array().expect("keys") {
            let p = k["p"].as_str().expect("p");
            assert_eq!(folder_key(p), k["key"].as_str().expect("key"), "{p:?}");
            assert_eq!(folder_name(p), k["name"].as_str().expect("name"), "{p:?}");
        }
        assert!(same_folder(Some("C:\\Code\\"), Some("c:/code")));
        assert!(!same_folder(None, Some("/a")));
    }
}
