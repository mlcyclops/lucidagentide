// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Box spacing audit, ported from `auditBoxes` in `desktop/scripts/demo_p_spacing_1.mjs` (ADR-0633).
//!
//! Three rules over the boxed controls of one surface:
//! - **touch**: two boxes not nested in each other sit closer than [`MIN_GAP`] (or overlap) while
//!   lined up on the other axis;
//! - **width**: text fields stacked on one left edge, less than 64 px apart, differ in width;
//! - **rhythm**: sibling cards are spaced unevenly, or their collapsed headers differ in height.
//!
//! [`audit_boxes`] is the pure rule set over a list of [`AuditBox`]es. [`audit_harness`] collects
//! the boxes from an [`egui_kittest::Harness`]: text inputs, buttons and combo boxes from the
//! accesskit tree, cards from [`report_card`].

use core::fmt;

use egui::accesskit::{NodeId, Role};
use egui::{Context, Id, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;

/// Smallest allowed gap between two boxes, in points (`MIN_GAP` in the TS).
pub const MIN_GAP: f32 = 6.0;

/// What a box is, which decides the rules it takes part in.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum BoxKind {
    /// A text field (`input` or `textarea`): touch and width rules.
    Field,
    /// Any other boxed control (button, select, bordered note): touch rule.
    Control,
    /// A card (`.set-coll`, `.set-sec`, `.set-tile`): touch and rhythm rules.
    Card {
        /// Name of the container the card is a direct child of; cards are compared per group.
        group: String,
        /// Header height when the card is collapsed, `None` when it is open.
        collapsed_header: Option<f32>,
    },
}

/// One boxed element on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct AuditBox {
    /// Name used in violation messages.
    pub name: String,
    /// Screen rect in points.
    pub rect: Rect,
    /// What the box is.
    pub kind: BoxKind,
    /// Index (into the same list) of the box this one is nested in, if any.
    pub parent: Option<usize>,
    /// Set when the original puts the box closer to others than [`MIN_GAP`].
    pub tight: Option<Tight>,
}

/// Why a box may stand closer than [`MIN_GAP`] ([`crate::clip`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Tight {
    /// One of a group of controls (its number) with this gap between them.
    Group(usize, f32),
    /// Its room is inside its own rect; others may start at its edge.
    Padded,
}

/// The smallest gap allowed between two boxes.
fn gap_between(a: &AuditBox, b: &AuditBox, min_gap: f32) -> f32 {
    match (a.tight, b.tight) {
        (Some(Tight::Padded), _) | (_, Some(Tight::Padded)) => 0.0,
        (Some(Tight::Group(i, gap)), Some(Tight::Group(j, _))) if i == j => gap.min(min_gap),
        _ => min_gap,
    }
}

/// Which rule a violation breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rule {
    /// Two boxes touch or overlap.
    Touch,
    /// Stacked text fields differ in width.
    Width,
    /// Sibling cards are unevenly spaced or have differing collapsed header heights.
    Rhythm,
}

impl Rule {
    /// The rule's name as the TS audit prints it.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Touch => "touch",
            Self::Width => "width",
            Self::Rhythm => "rhythm",
        }
    }
}

/// One broken rule, with the same message text the TS audit produces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// The rule broken.
    pub rule: Rule,
    /// Human-readable description, prefixed with `"<rule>: "` like the TS.
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

/// Result of one audit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditReport {
    /// Every violation found, in the TS audit's order.
    pub violations: Vec<Violation>,
}

impl AuditReport {
    /// True when no rule is broken.
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }

    /// True when at least one violation breaks `rule`.
    pub fn has(&self, rule: Rule) -> bool {
        self.violations.iter().any(|v| v.rule == rule)
    }
}

impl fmt::Display for AuditReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for v in &self.violations {
            writeln!(f, "{v}")?;
        }
        Ok(())
    }
}

/// `Math.round`: halves round up, toward positive infinity.
fn js_round(x: f32) -> f32 {
    (x + 0.5).floor()
}

fn nested(boxes: &[AuditBox], outer: usize, inner: usize) -> bool {
    let mut at = boxes[inner].parent;
    while let Some(p) = at {
        if p == outer {
            return true;
        }
        at = boxes[p].parent;
    }
    false
}

fn push(out: &mut Vec<Violation>, rule: Rule, message: String) {
    out.push(Violation { rule, message });
}

/// Runs the three spacing rules over `boxes` with the given minimum gap.
///
/// Boxes smaller than 8 points on either side are skipped, as in the TS.
pub fn audit_boxes(boxes: &[AuditBox], min_gap: f32) -> AuditReport {
    let mut out = Vec::new();
    let shown: Vec<usize> = (0..boxes.len())
        .filter(|&i| boxes[i].rect.width() >= 8.0 && boxes[i].rect.height() >= 8.0)
        .collect();

    // touch
    for (n, &i) in shown.iter().enumerate() {
        let (a, ra) = (&boxes[i], boxes[i].rect);
        for &j in &shown[n + 1..] {
            if nested(boxes, i, j) || nested(boxes, j, i) {
                continue;
            }
            let (b, rb) = (&boxes[j], boxes[j].rect);
            let min_gap = gap_between(a, b, min_gap);
            let overlap_x = ra.right().min(rb.right()) - ra.left().max(rb.left());
            let overlap_y = ra.bottom().min(rb.bottom()) - ra.top().max(rb.top());
            if overlap_x > 2.0 && overlap_y > 2.0 {
                push(
                    &mut out,
                    Rule::Touch,
                    format!("touch: {} overlaps {}", a.name, b.name),
                );
            } else if overlap_x > 2.0 {
                let gap = (rb.top() - ra.bottom()).max(ra.top() - rb.bottom());
                if gap < min_gap - 0.5 {
                    let msg = format!(
                        "touch: {} and {} are {}px apart vertically (min {min_gap})",
                        a.name,
                        b.name,
                        js_round(gap)
                    );
                    push(&mut out, Rule::Touch, msg);
                }
            } else if overlap_y > 2.0 {
                let gap = (rb.left() - ra.right()).max(ra.left() - rb.right());
                if gap < min_gap - 0.5 {
                    let msg = format!(
                        "touch: {} and {} are {}px apart horizontally (min {min_gap})",
                        a.name,
                        b.name,
                        js_round(gap)
                    );
                    push(&mut out, Rule::Touch, msg);
                }
            }
        }
    }

    // width
    let mut fields: Vec<&AuditBox> = shown
        .iter()
        .map(|&i| &boxes[i])
        .filter(|b| b.kind == BoxKind::Field)
        .collect();
    fields.sort_by(|p, q| p.rect.top().total_cmp(&q.rect.top()));
    for w in fields.windows(2) {
        let (p, q) = (w[0].rect, w[1].rect);
        if (p.left() - q.left()).abs() <= 2.0
            && q.top() - p.bottom() < 64.0
            && (p.width() - q.width()).abs() > 2.0
        {
            let msg = format!(
                "width: {} is {}px wide but {} under it is {}px",
                w[0].name,
                js_round(p.width()),
                w[1].name,
                js_round(q.width())
            );
            push(&mut out, Rule::Width, msg);
        }
    }

    rhythm(boxes, &shown, &mut out);
    AuditReport { violations: out }
}

/// Rhythm rule: sibling cards evenly spaced, collapsed headers one height.
fn rhythm(boxes: &[AuditBox], shown: &[usize], out: &mut Vec<Violation>) {
    let mut groups: Vec<&str> = Vec::new();
    for &i in shown {
        if let BoxKind::Card { group, .. } = &boxes[i].kind
            && !groups.contains(&group.as_str())
        {
            groups.push(group);
        }
    }
    for group in groups {
        let cards: Vec<(Rect, Option<f32>)> = shown
            .iter()
            .filter_map(|&i| match &boxes[i].kind {
                BoxKind::Card {
                    group: g,
                    collapsed_header,
                } if g == group => Some((boxes[i].rect, *collapsed_header)),
                _ => None,
            })
            .collect();
        let mut rows: Vec<Rect> = cards.iter().map(|c| c.0).collect();
        rows.sort_by(|p, q| p.top().total_cmp(&q.top()));
        let gaps: Vec<f32> = rows
            .windows(2)
            .filter(|w| w[1].top() >= w[0].bottom() - 1.0)
            .map(|w| js_round(w[1].top() - w[0].bottom()))
            .collect();
        if spread(&gaps) > 1.0 {
            let msg = format!(
                "rhythm: cards in {group} are {}px apart, not one even gap",
                join(&gaps)
            );
            push(out, Rule::Rhythm, msg);
        }
        let heads: Vec<f32> = cards.iter().filter_map(|c| c.1.map(js_round)).collect();
        if heads.len() > 1 && spread(&heads) > 1.0 {
            let msg = format!(
                "rhythm: collapsed card headers in {group} are {}px tall, not one height",
                join(&heads)
            );
            push(out, Rule::Rhythm, msg);
        }
    }
}

/// Max minus min; 0 for an empty list.
fn spread(xs: &[f32]) -> f32 {
    let max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let min = xs.iter().copied().fold(f32::INFINITY, f32::min);
    if xs.is_empty() { 0.0 } else { max - min }
}

fn join(xs: &[f32]) -> String {
    xs.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

/// A card reported by a widget for the audit, stored in the context for the current pass.
#[derive(Debug, Clone, Default)]
struct CardRegistry {
    pass: u64,
    cards: Vec<AuditBox>,
}

fn registry_id() -> Id {
    Id::unique("lucid-ui-kit-audit-cards")
}

/// Reports a card drawn this pass so [`audit_harness`] can see it.
///
/// ponytail: a card carries no layer, so it is audited even under a modal; take the `Ui` here
/// once a real card sits there.
///
/// `group` names the container the card is a direct child of; `collapsed_header` is the header
/// height when the card is collapsed. Cheap enough to call unconditionally.
pub fn report_card(
    ctx: &Context,
    name: &str,
    rect: Rect,
    group: &str,
    collapsed_header: Option<f32>,
) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let reg = d.get_temp_mut_or_default::<CardRegistry>(registry_id());
        if reg.pass != pass {
            reg.pass = pass;
            reg.cards.clear();
        }
        reg.cards.push(AuditBox {
            name: name.to_owned(),
            rect,
            kind: BoxKind::Card {
                group: group.to_owned(),
                collapsed_header,
            },
            parent: None,
            tight: None,
        });
    });
}

fn kind_of(role: Role) -> Option<BoxKind> {
    match role {
        Role::TextInput | Role::MultilineTextInput | Role::SearchInput | Role::PasswordInput => {
            Some(BoxKind::Field)
        }
        Role::Button | Role::ComboBox => Some(BoxKind::Control),
        _ => None,
    }
}

/// Collects the boxes of the harness's last frame: accesskit text inputs, buttons and combo boxes,
/// plus the cards reported through [`report_card`].
///
/// While a modal is open, the controls under it are left out: they take no clicks or focus, so
/// nothing drawn over them collides with them. The modal and every layer above it are kept.
///
/// Nesting comes from the accesskit tree between nodes, and from geometry between a card and
/// anything inside its rect (cards have no accesskit node of their own).
pub fn collect_boxes<State>(harness: &Harness<'_, State>) -> Vec<AuditBox> {
    let mut boxes: Vec<AuditBox> = harness
        .ctx
        .data(|d| d.get_temp::<CardRegistry>(registry_id()))
        .map(|r| r.cards)
        .unwrap_or_default();
    let cards = boxes.len();
    // Root node ids of the modal layer and the layers above it; `None` without a modal.
    let reachable: Option<Vec<NodeId>> = harness.ctx.memory(|m| {
        m.top_modal_layer()?;
        let above = m.layer_ids().filter(|&l| m.is_above_modal_layer(l));
        Some(above.map(|l| l.id.accesskit_id()).collect())
    });
    let clips = crate::clip::reported(&harness.ctx);
    let tight = crate::clip::tight(&harness.ctx);
    let mut ids = Vec::new();
    let mut parents = Vec::new();
    for node in harness.root().children_recursive() {
        let ak = node.accesskit_node();
        let Some(kind) = kind_of(ak.role()) else {
            continue;
        };
        if ak.bounding_box().is_none() {
            continue;
        }
        let role = format!("{:?}", ak.role()).to_lowercase();
        let name = match ak.label().filter(|l| !l.is_empty()) {
            Some(label) => format!("{role} \"{label}\""),
            None => role,
        };
        let mut up = Vec::new();
        let mut at = ak.parent();
        let mut covered = reachable.is_some();
        let mut rect = node.rect();
        while let Some(p) = at {
            if let Some((_, clip)) = clips.iter().find(|(id, _)| *id == p.locate().0) {
                rect = rect.intersect(*clip);
            }
            up.push(p.id());
            covered &= !reachable
                .as_ref()
                .is_some_and(|r| r.contains(&p.locate().0));
            at = p.parent();
        }
        // Scrolled wholly out of its viewport: nothing to collide with.
        if covered || !rect.is_positive() {
            continue;
        }
        ids.push(ak.id());
        parents.push(up);
        boxes.push(AuditBox {
            name,
            rect,
            kind,
            parent: None,
            tight: tight
                .iter()
                .enumerate()
                .filter(|(_, (r, _))| r.expand(0.5).contains_rect(rect))
                .min_by(|a, b| a.1.0.area().total_cmp(&b.1.0.area()))
                .map(|(n, (_, gap))| gap.map_or(Tight::Padded, |gap| Tight::Group(n, gap))),
        });
    }
    for n in 0..ids.len() {
        // nearest accesskit ancestor that is itself a box
        let up = &parents[n];
        let tree_parent = up
            .iter()
            .find_map(|id| ids.iter().position(|x| x == id))
            .map(|k| k + cards);
        boxes[n + cards].parent =
            tree_parent.or_else(|| innermost_card(&boxes[..cards], boxes[n + cards].rect, None));
    }
    for c in 0..cards {
        boxes[c].parent = innermost_card(&boxes[..cards], boxes[c].rect, Some(c));
    }
    boxes
}

fn innermost_card(cards: &[AuditBox], rect: Rect, skip: Option<usize>) -> Option<usize> {
    (0..cards.len())
        .filter(|&c| Some(c) != skip && cards[c].rect.contains_rect(rect) && cards[c].rect != rect)
        .min_by(|&a, &b| cards[a].rect.area().total_cmp(&cards[b].rect.area()))
}

/// Audits the harness's last frame with [`MIN_GAP`].
pub fn audit_harness<State>(harness: &Harness<'_, State>) -> AuditReport {
    audit_boxes(&collect_boxes(harness), MIN_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, pos2, vec2};
    use serde_json::Value;

    fn rect(v: &Value) -> Rect {
        let n: Vec<f32> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::as_conversions,
                    reason = "fixture coords fit f32"
                )]
                let f = x.as_f64().unwrap() as f32;
                f
            })
            .collect();
        Rect::from_min_max(Pos2::new(n[0], n[1]), Pos2::new(n[2], n[3]))
    }

    #[test]
    fn a_tight_group_keeps_its_own_gap_and_the_usual_one_to_others() {
        let at = |x: f32, tight| AuditBox {
            name: format!("box at {x}"),
            rect: Rect::from_min_size(pos2(x, 0.0), vec2(20.0, 20.0)),
            kind: BoxKind::Control,
            parent: None,
            tight,
        };
        let group = Some(Tight::Group(0, 2.0));
        let touch = |b: &[AuditBox]| audit_boxes(b, MIN_GAP).violations.len();
        assert_eq!(touch(&[at(0.0, group), at(22.0, group)]), 0);
        assert_eq!(
            touch(&[at(0.0, group), at(21.0, group)]),
            1,
            "closer than its gap"
        );
        assert_eq!(touch(&[at(0.0, group), at(22.0, None)]), 1, "to a stranger");
        assert_eq!(
            touch(&[at(0.0, group), at(22.0, Some(Tight::Group(1, 2.0)))]),
            1
        );
        assert_eq!(touch(&[at(0.0, Some(Tight::Padded)), at(20.0, None)]), 0);
        assert_eq!(
            touch(&[at(0.0, Some(Tight::Padded)), at(10.0, None)]),
            1,
            "overlap"
        );
    }

    #[test]
    fn audit_matches_ts_golden() {
        let json: Value = serde_json::from_str(include_str!(
            "../../../fixtures/lucid-ui-kit/audit/cases.json"
        ))
        .unwrap();
        let min_gap = json["min_gap"].as_f64().unwrap();
        assert!((min_gap - 6.0).abs() < f64::EPSILON);
        for (case, c) in json["cases"].as_object().unwrap() {
            let raw = c["boxes"].as_array().unwrap();
            let names: Vec<&str> = raw.iter().map(|b| b["name"].as_str().unwrap()).collect();
            let boxes: Vec<AuditBox> = raw
                .iter()
                .map(|b| AuditBox {
                    name: b["name"].as_str().unwrap().to_owned(),
                    rect: rect(&b["rect"]),
                    kind: match b["kind"].as_str().unwrap() {
                        "field" => BoxKind::Field,
                        "control" => BoxKind::Control,
                        _ => BoxKind::Card {
                            group: b["group"].as_str().unwrap().to_owned(),
                            collapsed_header: b["header"].as_f64().map(|h| {
                                #[expect(
                                    clippy::cast_possible_truncation,
                                    clippy::as_conversions,
                                    reason = "fixture value fits f32"
                                )]
                                let f = h as f32;
                                f
                            }),
                        },
                    },
                    tight: None,
                    parent: b["parent"]
                        .as_str()
                        .map(|p| names.iter().position(|n| *n == p).unwrap()),
                })
                .collect();
            let got: Vec<String> = audit_boxes(&boxes, MIN_GAP)
                .violations
                .into_iter()
                .map(|v| v.message)
                .collect();
            let want: Vec<String> = c["expected"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(got, want, "case {case}");
        }
    }

    const FIELD_W: f32 = 240.0;

    /// Draws a settings-like form; `Layout::Bad` packs it wrong in all three ways.
    #[derive(Clone, Copy, PartialEq)]
    enum Layout {
        Good,
        Bad,
    }

    fn form(ui: &mut egui::Ui, layout: Layout) {
        let bad = layout == Layout::Bad;
        let gap = if bad { 0.0 } else { 10.0 };
        let mut a = String::from("Ada");
        let mut b = String::from("ada@example.com");
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        ui.add(
            egui::TextEdit::singleline(&mut a)
                .hint_text("Name")
                .desired_width(FIELD_W),
        );
        ui.add(
            egui::TextEdit::singleline(&mut b)
                .hint_text("Email")
                .desired_width(if bad { FIELD_W - 60.0 } else { FIELD_W }),
        );
        ui.horizontal(|ui| {
            let _save = ui.button("Save");
            let _cancel = ui.button("Cancel");
        });
        ui.add_space(12.0);
        let top = ui.cursor().top();
        let card_gaps: [f32; 3] = if bad { [12.0, 24.0, 12.0] } else { [12.0; 3] };
        let mut y = top;
        for (k, g) in card_gaps.iter().enumerate() {
            let r = Rect::from_min_size(pos2(ui.min_rect().left(), y), vec2(300.0, 40.0));
            ui.painter()
                .rect_stroke(r, 4.0, (1.0, egui::Color32::GRAY), egui::StrokeKind::Inside);
            report_card(ui.ctx(), &format!("card {k}"), r, "list", Some(40.0));
            y = r.bottom() + g;
        }
        ui.allocate_space(vec2(300.0, y - top));
    }

    fn run(layout: Layout) -> AuditReport {
        let mut h = Harness::builder()
            .with_size(vec2(400.0, 400.0))
            .build_ui(move |ui| form(ui, layout));
        h.run_steps(3);
        audit_harness(&h)
    }

    #[test]
    fn audit_good_layout_is_clean() {
        let report = run(Layout::Good);
        assert!(report.is_clean(), "{report}");
    }

    /// A "Send" button mid-screen with an "Inspect" button drawn over it, on a modal or on a
    /// plain foreground area.
    #[derive(Clone, Copy)]
    enum Over {
        Modal,
        Area,
    }

    fn overlap(over: Over) -> AuditReport {
        let mut h = Harness::builder()
            .with_size(vec2(400.0, 400.0))
            .build_ui(move |ui| {
                let mid = ui.ctx().content_rect().center();
                let under = Rect::from_center_size(mid, vec2(200.0, 80.0));
                let _send = ui.put(under, egui::Button::new("Send"));
                let id = Id::unique("over");
                let inspect = |ui: &mut egui::Ui| {
                    let _inspect = ui.button("Inspect");
                };
                match over {
                    Over::Modal => {
                        egui::Modal::new(id).show(ui.ctx(), inspect);
                    }
                    Over::Area => {
                        egui::Area::new(id)
                            .order(egui::Order::Foreground)
                            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                            .show(ui.ctx(), inspect);
                    }
                }
            });
        h.run_steps(3);
        audit_harness(&h)
    }

    #[test]
    fn audit_skips_controls_under_a_modal() {
        let report = overlap(Over::Modal);
        assert!(report.is_clean(), "{report}");
        let report = overlap(Over::Area);
        assert!(
            report.has(Rule::Touch),
            "no modal, so a collision:\n{report}"
        );
    }

    #[test]
    fn audit_bad_layout_names_each_rule() {
        let report = run(Layout::Bad);
        for rule in [Rule::Touch, Rule::Width, Rule::Rhythm] {
            assert!(report.has(rule), "missing {} in:\n{report}", rule.as_str());
        }
    }
}
