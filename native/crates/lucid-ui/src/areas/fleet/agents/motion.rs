// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What each mini Lucid of the rail is doing besides its state (`desktop/renderer/agents_rail.ts`): a glance about
//! once a minute, and the eyes that follow a tile on the move.

use std::collections::HashMap;

use super::art::ArtState;
use super::store::AgentRecord;
use crate::areas::lucid_art::{AROUND_S, Doing, GLANCE_S};

/// `NOTICE_MS`: how long the others look at a tile that was moved.
const NOTICE_S: f64 = 2.0;

/// Where a figure looks after a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Eyes {
    Up,
    Down,
    Around,
}

/// The rail's figures in motion.
#[derive(Debug, Default)]
pub(super) struct Motion {
    /// Nothing moves: reduced motion, or the performance mode "minimal".
    pub(super) still: bool,
    /// Glances may start: the full performance tier, without reduced motion.
    pub(super) glances: bool,
    /// The one who glances, and since when.
    glance: Option<(String, f64)>,
    /// When the next glance starts.
    due: Option<f64>,
    /// Who looks where, and since when.
    eyes: HashMap<String, (Eyes, f64)>,
}

/// 0 to 1, another one at each time: enough to pick who glances.
fn chance(now: f64) -> f64 {
    ((now * 12.9898).sin() * 43_758.545_3).rem_euclid(1.0)
}

impl Motion {
    /// One glance about once a minute for the whole rail, by one of the `idle` Agents.
    pub(super) fn tick(&mut self, now: f64, idle: &[&str]) {
        if self.glance.as_ref().is_some_and(|g| now - g.1 >= GLANCE_S) {
            self.glance = None;
        }
        self.eyes.retain(|_, (e, at)| {
            now - *at
                < if *e == Eyes::Around {
                    AROUND_S
                } else {
                    NOTICE_S
                }
        });
        let Some(due) = self.due else {
            // `glanceDelay`: about a minute, so that the list never moves in unison.
            self.due = Some(now + 5.0 + chance(now) * 50.0);
            return;
        };
        if now < due {
            return;
        }
        self.due = Some(now + 52.0 + chance(now) * 16.0);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            clippy::cast_sign_loss,
            reason = "an index into a short list"
        )]
        let i = (chance(now + 1.0) * idle.len() as f64) as usize;
        self.glance = idle.get(i).map(|id| ((*id).to_owned(), now));
    }

    /// Agent `id` went from place `from` to place `to` of `after`: it looks around, and those it passed and its new
    /// neighbors look at it (`lookDirs`).
    pub(super) fn moved(&mut self, after: &[AgentRecord], from: usize, to: usize, now: f64) {
        self.eyes.clear();
        let (lo, hi) = (from.min(to.saturating_sub(1)), from.max(to + 1));
        for (i, a) in after.iter().enumerate() {
            let eyes = match i.cmp(&to) {
                std::cmp::Ordering::Equal => Eyes::Around,
                std::cmp::Ordering::Less if i >= lo => Eyes::Down,
                std::cmp::Ordering::Greater if i <= hi => Eyes::Up,
                _ => continue,
            };
            self.eyes.insert(a.id.clone(), (eyes, now));
        }
    }

    /// What `id` does now. `watch` is the direction of a tile that is dragged past it.
    pub(super) fn doing(&self, id: &str, st: ArtState, watch: Option<bool>, now: f64) -> Doing {
        let work = st == ArtState::Work;
        if let Some(up) = watch {
            return Doing::Watch { up, work };
        }
        match self.eyes.get(id) {
            Some((Eyes::Around, at)) => Doing::Around {
                since: now - at,
                work,
            },
            Some((e, _)) => Doing::Watch {
                up: *e == Eyes::Up,
                work,
            },
            None if work => Doing::Work,
            None => match &self.glance {
                Some((who, at)) if who == id => Doing::Glance(now - at),
                _ => Doing::Idle,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::{AgentsDoc, load_doc};
    use super::*;

    fn four() -> AgentsDoc {
        let agents: Vec<_> = ["/a", "/b", "/c", "/d"]
            .iter()
            .map(|p| serde_json::json!({ "id": p, "path": p, "name": null, "theme": "lucid", "hue": 145 }))
            .collect();
        load_doc(Some(
            &serde_json::json!({ "v": 1, "agents": agents }).to_string(),
        ))
    }

    #[test]
    fn a_moved_agent_looks_around_and_the_passed_ones_look_at_it() {
        let doc = four();
        assert_eq!(doc.agents.len(), 4, "{doc:?}");
        let mut m = Motion::default();
        // From the first place to the third: the two it passed and the one below look at it.
        m.moved(&doc.agents, 0, 2, 10.0);
        let doing = |m: &Motion, i: usize| m.doing(&doc.agents[i].id, ArtState::Idle, None, 10.5);
        let watch = |up| Doing::Watch { up, work: false };
        assert_eq!(doing(&m, 0), watch(false));
        assert_eq!(doing(&m, 1), watch(false));
        assert!(matches!(doing(&m, 2), Doing::Around { .. }));
        assert_eq!(doing(&m, 3), watch(true));
        m.tick(12.5, &[]);
        assert_eq!(doing(&m, 0), Doing::Idle, "for two seconds");
    }

    #[test]
    fn one_idle_agent_glances_about_once_a_minute() {
        let mut m = Motion::default();
        let mut starts = Vec::new();
        let mut last = None;
        for i in 0..3000_u32 {
            let now = f64::from(i) * 0.1;
            m.tick(now, &["/a", "/b"]);
            let who = ["/a", "/b"]
                .iter()
                .filter(|id| matches!(m.doing(id, ArtState::Idle, None, now), Doing::Glance(_)))
                .count();
            assert!(who <= 1);
            let on = (who == 1).then_some(());
            if on.is_some() && last.is_none() {
                starts.push(now);
            }
            last = on;
        }
        assert!(
            (4..=6).contains(&starts.len()),
            "in five minutes: {starts:?}"
        );
    }
}
