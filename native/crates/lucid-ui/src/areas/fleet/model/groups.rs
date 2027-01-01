// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Named lane GROUPS on the fleet grid (port of `desktop/renderer/lane_groups.ts`): which groups exist, which lane
//! belongs where, which are collapsed, and how the grid's flat card order folds into sections. Groups partition
//! the PRESENTATION only. JSON reading lives with the caller (no JSON crate here): it hands the string-typed
//! entries to [`load_groups`]; [`save_groups`] writes the payload.

use super::{clip_utf16, fold_ws, js_trim};
use std::fmt::Write as _;

/// Group name cap, in UTF-16 units.
const NAME_CAP: usize = 40;

/// The group model. Maps keep insertion order, as the TS objects do, so [`save_groups`] writes the same bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LaneGroups {
    /// Creation order, also the render order of the sections.
    pub(crate) groups: Vec<String>,
    /// `(lane id, group name)`; a lane not listed is ungrouped.
    pub(crate) by_lane: Vec<(String, String)>,
    /// Collapsed group names.
    pub(crate) collapsed: Vec<String>,
}

impl LaneGroups {
    /// The group a lane is assigned to, if any (it may name a group that no longer exists).
    pub(crate) fn group_of(&self, lane_id: &str) -> Option<&str> {
        self.by_lane
            .iter()
            .find(|(id, _)| id == lane_id)
            .map(|(_, g)| g.as_str())
    }

    /// Whether a group is collapsed.
    pub(crate) fn is_collapsed(&self, group: &str) -> bool {
        self.collapsed.iter().any(|g| g == group)
    }

    fn has_group(&self, group: &str) -> bool {
        self.groups.iter().any(|g| g == group)
    }
}

/// Builds the model from a parsed payload's string-typed entries (`groups` array strings, `byLane` entries whose
/// value is a string, `collapsed` keys), dropping anything that names no known group. Malformed JSON is the
/// caller's: it passes empty slices and gets no groups.
pub(crate) fn load_groups(
    groups: &[&str],
    by_lane: &[(&str, &str)],
    collapsed: &[&str],
) -> LaneGroups {
    let mut out = LaneGroups::default();
    for g in groups {
        // PORT-QUIRK: the dedupe test reads the raw name but the capped name is stored, so two long names sharing
        // their first 40 units both load (a duplicate group).
        if !g.is_empty() && !out.has_group(g) {
            out.groups.push(clip_utf16(g, NAME_CAP).to_owned());
        }
    }
    for (id, g) in by_lane {
        if out.has_group(g) {
            set_lane(&mut out.by_lane, id, g);
        }
    }
    for g in collapsed {
        if out.has_group(g) && !out.is_collapsed(g) {
            out.collapsed.push((*g).to_owned());
        }
    }
    out
}

fn set_lane(by_lane: &mut Vec<(String, String)>, id: &str, g: &str) {
    match by_lane.iter_mut().find(|(k, _)| k == id) {
        Some(e) => g.clone_into(&mut e.1),
        None => by_lane.push((id.to_owned(), g.to_owned())),
    }
}

/// `JSON.stringify` of a string.
fn json_str(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The persisted payload, byte-identical to the TS `JSON.stringify`.
pub(crate) fn save_groups(g: &LaneGroups) -> String {
    let mut out = String::from("{\"groups\":[");
    for (i, n) in g.groups.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_str(&mut out, n);
    }
    out.push_str("],\"byLane\":{");
    for (i, (id, n)) in g.by_lane.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_str(&mut out, id);
        out.push(':');
        json_str(&mut out, n);
    }
    out.push_str("},\"collapsed\":{");
    for (i, n) in g.collapsed.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_str(&mut out, n);
        out.push_str(":true");
    }
    out.push_str("}}");
    out
}

/// Creates (or returns) a group by name: whitespace folded, trimmed, capped, deduped exactly. A blank name creates
/// nothing (`None`).
pub(crate) fn create_group(g: &LaneGroups, name: &str) -> (LaneGroups, Option<String>) {
    let n = clip_utf16(js_trim(&fold_ws(name)), NAME_CAP).to_owned();
    if n.is_empty() {
        return (g.clone(), None);
    }
    let mut next = g.clone();
    if !g.has_group(&n) {
        next.groups.push(n.clone());
    }
    (next, Some(n))
}

/// Assigns a lane to an existing group, or ungroups it with `None`. An unknown group changes nothing.
pub(crate) fn assign_lane(g: &LaneGroups, lane_id: &str, group: Option<&str>) -> LaneGroups {
    let mut next = g.clone();
    match group {
        None => next.by_lane.retain(|(id, _)| id != lane_id),
        Some(n) if g.has_group(n) => set_lane(&mut next.by_lane, lane_id, n),
        Some(_) => {}
    }
    next
}

/// Whether a lane's card is folded away: it sits in an EXISTING group the user collapsed.
pub(crate) fn lane_collapsed(g: &LaneGroups, lane_id: &str) -> bool {
    g.group_of(lane_id)
        .is_some_and(|n| g.is_collapsed(n) && g.has_group(n))
}

/// Flips a group's collapsed state (only an existing group can be collapsed).
pub(crate) fn toggle_collapsed(g: &LaneGroups, group: &str) -> LaneGroups {
    let mut next = g.clone();
    if g.is_collapsed(group) {
        next.collapsed.retain(|n| n != group);
    } else if g.has_group(group) {
        next.collapsed.push(group.to_owned());
    }
    next
}

/// Disbands a group: it and its collapse state go; its lanes become ungrouped (never removed).
pub(crate) fn remove_group(g: &LaneGroups, group: &str) -> LaneGroups {
    LaneGroups {
        groups: g.groups.iter().filter(|n| *n != group).cloned().collect(),
        by_lane: g
            .by_lane
            .iter()
            .filter(|(_, n)| n != group)
            .cloned()
            .collect(),
        collapsed: g
            .collapsed
            .iter()
            .filter(|n| *n != group)
            .cloned()
            .collect(),
    }
}

/// Drops assignments for lanes that no longer exist. Groups survive empty.
pub(crate) fn prune_lanes(g: &LaneGroups, live_ids: &[&str]) -> LaneGroups {
    let mut next = g.clone();
    next.by_lane
        .retain(|(id, _)| live_ids.contains(&id.as_str()));
    next
}

/// One grid section: a named group (or `None`, the ungrouped tail) and its lane ids in flat order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupSection {
    /// Group name, `None` for the ungrouped tail.
    pub(crate) group: Option<String>,
    /// Lane ids, in the grid's flat order.
    pub(crate) ids: Vec<String>,
}

/// Folds the flat order into sections: each group with members (creation order), then the ungrouped tail
/// (including dangling assignments). Order within a section is exactly `order`.
pub(crate) fn group_sections(order: &[&str], g: &LaneGroups) -> Vec<GroupSection> {
    let mut out = Vec::new();
    for name in &g.groups {
        let ids: Vec<String> = order
            .iter()
            .filter(|id| g.group_of(id) == Some(name.as_str()))
            .map(|s| (*s).to_owned())
            .collect();
        if !ids.is_empty() {
            out.push(GroupSection {
                group: Some(name.clone()),
                ids,
            });
        }
    }
    let loose: Vec<String> = order
        .iter()
        .filter(|id| !g.group_of(id).is_some_and(|n| g.has_group(n)))
        .map(|s| (*s).to_owned())
        .collect();
    if !loose.is_empty() {
        out.push(GroupSection {
            group: None,
            ids: loose,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seeded() -> LaneGroups {
        let g = load_groups(&[], &[], &[]);
        let g = create_group(&g, "backend").0;
        let g = create_group(&g, "docs").0;
        let g = assign_lane(&g, "a", Some("backend"));
        let g = assign_lane(&g, "c", Some("backend"));
        assign_lane(&g, "d", Some("docs"))
    }
    fn sec(group: Option<&str>, ids: &[&str]) -> GroupSection {
        GroupSection {
            group: group.map(Into::into),
            ids: ids.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn sections() {
        assert_eq!(
            group_sections(&["a", "b", "c", "d"], &seeded()),
            [
                sec(Some("backend"), &["a", "c"]),
                sec(Some("docs"), &["d"]),
                sec(None, &["b"])
            ]
        );
        let empty = create_group(&LaneGroups::default(), "empty").0;
        assert_eq!(group_sections(&["x"], &empty), [sec(None, &["x"])]);
    }

    #[test]
    fn create_trims_caps_dedupes() {
        let g0 = LaneGroups::default();
        assert_eq!(
            create_group(&g0, "  api   team ").1.as_deref(),
            Some("api team")
        );
        assert_eq!(create_group(&g0, "   ").1, None);
        let once = create_group(&g0, "x").0;
        assert_eq!(create_group(&once, "x").0.groups, ["x"]);
    }

    #[test]
    fn assign_unknown_refused() {
        let g = seeded();
        assert_eq!(assign_lane(&g, "a", Some("nope")), g);
        assert_eq!(
            group_sections(&["a"], &assign_lane(&g, "a", None)),
            [sec(None, &["a"])]
        );
    }

    #[test]
    fn disband_frees_lanes() {
        let after = remove_group(&seeded(), "backend");
        assert_eq!(
            group_sections(&["a", "b", "c", "d"], &after),
            [sec(Some("docs"), &["d"]), sec(None, &["a", "b", "c"])]
        );
    }

    #[test]
    fn prune_keeps_empty_group() {
        let after = prune_lanes(&seeded(), &["b", "d"]);
        assert_eq!(after.groups, ["backend", "docs"]);
        assert_eq!(
            group_sections(&["b", "d"], &after),
            [sec(Some("docs"), &["d"]), sec(None, &["b"])]
        );
    }

    #[test]
    fn collapse_hides_own_lanes() {
        let g = toggle_collapsed(&seeded(), "backend");
        let hidden: Vec<&str> = ["a", "b", "c", "d"]
            .into_iter()
            .filter(|id| lane_collapsed(&g, id))
            .collect();
        assert_eq!(hidden, ["a", "c"]);
        assert!(!lane_collapsed(&toggle_collapsed(&g, "backend"), "a"));
        assert!(!lane_collapsed(&remove_group(&g, "backend"), "a"));
        let dangling = LaneGroups {
            groups: vec![],
            by_lane: vec![("a".into(), "gone".into())],
            collapsed: vec!["gone".into()],
        };
        assert!(!lane_collapsed(&dangling, "a"));
        assert!(g.is_collapsed("backend"));
        assert!(!toggle_collapsed(&g, "backend").is_collapsed("backend"));
        assert!(!remove_group(&g, "backend").is_collapsed("backend"));
    }

    #[test]
    fn load_drops_unknown_groups() {
        assert_eq!(load_groups(&[], &[("a", "ghost-group")], &[]).by_lane, []);
        let g = seeded();
        let by: Vec<(&str, &str)> = g
            .by_lane
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        let gs: Vec<&str> = g.groups.iter().map(String::as_str).collect();
        assert_eq!(load_groups(&gs, &by, &[]), g);
    }

    #[test]
    fn golden() {
        let mut n = 0;
        for c in crate::areas::fleet::model::golden::cases() {
            let got = match c.f.as_str() {
                "createGroup" => create_group(&LaneGroups::default(), &c.args[0])
                    .1
                    .unwrap_or_else(|| "<none>".into()),
                "saveSeeded" => save_groups(&toggle_collapsed(&seeded(), "backend")),
                "saveEscapes" => {
                    let g = create_group(&LaneGroups::default(), &c.args[0]).0;
                    let name = g.groups[0].clone();
                    save_groups(&assign_lane(&g, &c.args[1], Some(&name)))
                }
                _ => continue,
            };
            assert_eq!(got, c.expected, "{} {:?}", c.f, c.args);
            n += 1;
        }
        assert!(n >= 4, "groups golden cases missing");
    }
}
