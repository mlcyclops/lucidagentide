// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The preview snapshots each agent took, kept per lane (`desktop/renderer/lane_shots.ts`,
//! P-LANESHOTS.1): a ring of the last [`LANE_SHOT_CAP`] thumbnails per lane, at most
//! [`LANE_SHOT_LANES`] lanes, an identical consecutive picture dropped.
//!
//! Like the TS module the store is process state ([`record_lane_shot`], [`lane_shots`]); the
//! preview port feeds it. Everything in a shot came from a page an agent wrote, so only a base64
//! raster data URL is ever kept, and the strip labels it "From the agent".

use std::sync::{Arc, Mutex, PoisonError};

/// One picture an agent's preview took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneShot {
    /// The lane that took it (`"main"` for the main composer).
    pub lane_id: String,
    /// When, ms since the epoch.
    pub at: i64,
    /// A `data:image/(png|jpeg|webp);base64,` URL.
    pub data_url: String,
    /// The file name or host, at most 160 chars.
    pub title: String,
    /// The previewed path, at most 1024 chars.
    pub path: String,
}

/// Pictures kept per lane; the oldest goes first.
pub const LANE_SHOT_CAP: usize = 8;
/// Lanes kept at once; the lane recorded least recently is forgotten first.
pub const LANE_SHOT_LANES: usize = 32;
/// A thumbnail fits inside this box.
pub const LANE_THUMB_MAX_W: f64 = 480.0;
/// A thumbnail fits inside this box.
pub const LANE_THUMB_MAX_H: f64 = 480.0;
/// A stored data URL longer than this is refused.
pub const LANE_SHOT_MAX_CHARS: usize = 400_000;

/// A cheap fingerprint of a data URL: FNV-1a over its length, at most ~2k evenly spaced
/// characters and the tail (`shotHash`). A match is confirmed by a full compare before a drop.
pub fn shot_hash(s: &str) -> String {
    let b = s.as_bytes();
    let n = b.len();
    let mut h: u32 = 0x811c_9dc5;
    let mut mix = |c: u32| {
        h ^= c;
        h = h.wrapping_mul(0x0100_0193);
    };
    let n32 = u32::try_from(n).unwrap_or(u32::MAX);
    mix(n32 & 0xffff);
    mix(n32 >> 16);
    let step = (n / 2048).max(1);
    for &c in b.iter().step_by(step) {
        mix(u32::from(c));
    }
    for &c in &b[n.saturating_sub(64)..] {
        mix(u32::from(c));
    }
    format!("{n}:{h:x}")
}

/// Is this a data URL the strip may show (`isLaneShotUrl`)?
pub fn is_lane_shot_url(s: &str) -> bool {
    if s.len() > LANE_SHOT_MAX_CHARS {
        return false;
    }
    let Some(b64) = s.strip_prefix("data:image/").and_then(|t| {
        ["png;base64,", "jpeg;base64,", "webp;base64,"]
            .iter()
            .find_map(|p| t.strip_prefix(p))
    }) else {
        return false;
    };
    let body = b64.trim_end_matches('=');
    !body.is_empty()
        && body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
}

/// Bytes the base64 payload decodes to, for the chip's size line.
pub fn decoded_len(data_url: &str) -> usize {
    let b64 = data_url.split_once(',').map_or("", |(_, b)| b);
    let body = b64.trim_end_matches('=').len();
    body * 3 / 4
}

/// The thumbnail size that fits `w` x `h` inside the max box without upscaling; zero for an
/// empty input (`laneThumbSize`).
pub fn lane_thumb_size(w: f64, h: f64) -> (u32, u32) {
    if !(w > 0.0 && h > 0.0 && w.is_finite() && h.is_finite()) {
        return (0, 0);
    }
    let k = (LANE_THUMB_MAX_W / w).min(LANE_THUMB_MAX_H / h).min(1.0);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "rounded, positive and at most 480"
    )]
    let px = |v: f64| ((v * k).round() as u32).max(1);
    (px(w), px(h))
}

#[derive(Debug)]
struct LaneRing {
    id: String,
    shots: Arc<[LaneShot]>,
    hash: String,
}

/// The rings, least recently recorded first.
#[derive(Debug, Default)]
pub(super) struct Rings(Vec<LaneRing>);

impl Rings {
    /// `recordLaneShot`.
    fn record(&mut self, shot: LaneShot) {
        if shot.lane_id.is_empty() || !is_lane_shot_url(&shot.data_url) {
            return;
        }
        let hash = shot_hash(&shot.data_url);
        let at = self.0.iter().position(|r| r.id == shot.lane_id);
        if let Some(p) = at.map(|i| &self.0[i])
            && p.hash == hash
            && p.shots.last().is_some_and(|l| l.data_url == shot.data_url)
        {
            return;
        }
        let prev = at.map(|i| self.0.remove(i));
        let clean = LaneShot {
            title: shot.title.chars().take(160).collect(),
            path: shot.path.chars().take(1024).collect(),
            ..shot
        };
        let mut v: Vec<LaneShot> = prev.map(|p| p.shots.to_vec()).unwrap_or_default();
        v.push(clean);
        let skip = v.len().saturating_sub(LANE_SHOT_CAP);
        let shots: Arc<[LaneShot]> = v.drain(skip..).collect();
        self.0.push(LaneRing {
            id: shots[0].lane_id.clone(),
            shots,
            hash,
        });
        let over = self.0.len().saturating_sub(LANE_SHOT_LANES);
        self.0.drain(..over);
    }

    fn get(&self, lane: &str) -> Arc<[LaneShot]> {
        self.0
            .iter()
            .find(|r| r.id == lane)
            .map_or_else(|| Arc::from([]), |r| Arc::clone(&r.shots))
    }
}

static RINGS: Mutex<Rings> = Mutex::new(Rings(Vec::new()));

/// Records one picture for its lane. Ignored when the lane id is empty, the image is not a raster
/// data URL (or is oversized), or it equals the lane's newest picture. The caller repaints.
pub fn record_lane_shot(shot: LaneShot) {
    RINGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .record(shot);
}

/// A lane's pictures, oldest first. A later record never changes a returned snapshot.
pub fn lane_shots(lane_id: &str) -> Arc<[LaneShot]> {
    RINGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(lane_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(n: usize) -> String {
        format!("data:image/png;base64,iVBORw0KGgo{n}AAAA")
    }
    fn shot(lane: &str, n: usize) -> LaneShot {
        LaneShot {
            lane_id: lane.into(),
            at: 1_700_000_000_000,
            data_url: url(n),
            title: format!("page {n}.html"),
            path: format!("C:/work/page{n}.html"),
        }
    }
    fn urls(r: &Rings, lane: &str) -> Vec<String> {
        r.get(lane).iter().map(|s| s.data_url.clone()).collect()
    }

    #[test]
    fn keeps_the_newest_cap_oldest_first() {
        let mut r = Rings::default();
        for n in 1..=LANE_SHOT_CAP + 3 {
            r.record(shot("a", n));
        }
        let got = urls(&r, "a");
        assert_eq!(got.len(), LANE_SHOT_CAP);
        assert_eq!(got[0], url(4));
        assert_eq!(got[LANE_SHOT_CAP - 1], url(LANE_SHOT_CAP + 3));
    }

    #[test]
    fn drops_identical_consecutive_keeps_non_consecutive_repeat() {
        let mut r = Rings::default();
        r.record(shot("a", 1));
        r.record(LaneShot {
            title: "same pixels, later".into(),
            ..shot("a", 1)
        });
        assert_eq!(r.get("a")[0].title, "page 1.html");
        r.record(shot("a", 2));
        r.record(shot("a", 1));
        assert_eq!(urls(&r, "a"), [url(1), url(2), url(1)]);
    }

    #[test]
    fn lanes_isolated_and_snapshots_stable() {
        let mut r = Rings::default();
        r.record(shot("a", 1));
        let before = r.get("a");
        r.record(shot("b", 2));
        r.record(shot("a", 3));
        assert_eq!(before.len(), 1);
        assert_eq!(urls(&r, "a"), [url(1), url(3)]);
        assert_eq!(urls(&r, "b"), [url(2)]);
        assert!(r.get("none").is_empty());
    }

    #[test]
    fn refuses_bad_lane_or_url() {
        let mut r = Rings::default();
        r.record(shot("", 1));
        for bad in [
            "javascript:alert(1)".to_owned(),
            "data:image/svg+xml;base64,PHN2Zz4=".to_owned(),
            "data:image/png;base64,AAA\" onerror=\"x".to_owned(),
            format!("data:image/png;base64,{}", "A".repeat(LANE_SHOT_MAX_CHARS)),
        ] {
            r.record(LaneShot {
                data_url: bad,
                ..shot("bad", 1)
            });
        }
        assert!(r.get("").is_empty());
        assert!(r.get("bad").is_empty());
        assert!(is_lane_shot_url("data:image/webp;base64,UklGRg=="));
        assert!(is_lane_shot_url("data:image/jpeg;base64,/9j/4AAQ"));
    }

    #[test]
    fn forgets_least_recently_recorded_lane() {
        let mut r = Rings::default();
        for n in 0..=LANE_SHOT_LANES {
            r.record(shot(&format!("many-{n}"), n));
        }
        assert!(r.get("many-0").is_empty());
        assert_eq!(r.get("many-1").len(), 1);
        assert_eq!(r.get(&format!("many-{LANE_SHOT_LANES}")).len(), 1);
    }

    #[test]
    fn hash_and_sizes() {
        let a = url(1);
        assert_eq!(shot_hash(&a), shot_hash(&a.clone()));
        assert_ne!(shot_hash(&a), shot_hash(&url(2)));
        assert_ne!(shot_hash(&a), shot_hash(&format!("{a}A")));
        assert_eq!(lane_thumb_size(1200.0, 800.0), (480, 320));
        assert_eq!(lane_thumb_size(400.0, 1200.0), (160, 480));
        assert_eq!(lane_thumb_size(300.0, 200.0), (300, 200));
        assert_eq!(lane_thumb_size(0.0, 200.0), (0, 0));
        assert_eq!(lane_thumb_size(f64::NAN, 200.0), (0, 0));
        assert_eq!(decoded_len("data:image/png;base64,AAAA"), 3);
    }
}
