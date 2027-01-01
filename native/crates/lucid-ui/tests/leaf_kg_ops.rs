// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/kg_ops.test.ts`.

use std::collections::HashSet;

use lucid_ui::kg::ops::{
    Edge, Fact, FitBox, FitOpts, FrameInputs, GraphData, HitNode, ISOLATE_GRAVITY, KE_REST,
    LABEL_ALL_SCALE, MAX_SPEED, Node, PresettleOpts, SEED_SPACING, SettleStart, SimBody,
    add_edge_optimistic, apply_forget, chain_pairs, fit_transform, frame_work, hub_ids,
    match_nodes, node_at_point, presettle, remove_edge_optimistic, resolve_relation_label,
    robust_box, seed_order, settle_done, settle_start, spiral_point, step_forces, toggle_pick,
    zoom_lod,
};

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn run(frames: u32) -> SettleStart {
    SettleStart {
        frames,
        needs_fit: false,
    }
}

#[test]
fn settle_start_by_seeded_share() {
    assert_eq!(
        settle_start(40, 40, 480),
        SettleStart {
            frames: 480,
            needs_fit: true
        }
    );
    assert_eq!(settle_start(36, 40, 480), run(360));
    assert_eq!(settle_start(32, 40, 480), run(360));
    assert_eq!(settle_start(0, 40, 480), run(0));
    assert_eq!(settle_start(10, 40, 480), run(0));
    assert_eq!(settle_start(9, 10, 100).frames, 0);
    assert_eq!(settle_start(0, 0, 480), run(0));
}

#[test]
fn settle_done_after_grace_only() {
    assert!(settle_done(40.0 * KE_REST * 0.5, 40, 100, 30));
    assert!(!settle_done(40.0 * KE_REST * 10.0, 40, 100, 30));
    assert!(!settle_done(0.0, 40, 10, 30));
    assert!(!settle_done(0.0, 40, 30, 30));
    assert!(settle_done(0.0, 40, 31, 30));
    assert!(!settle_done(0.0, 0, 100, 30));
}

fn node(id: &str, name: &str, count: u64) -> Node {
    Node {
        id: id.into(),
        name: name.into(),
        count,
    }
}

fn edge(from: &str, to: &str, relation: &str) -> Edge {
    Edge {
        from: from.into(),
        to: to.into(),
        relation: relation.into(),
    }
}

fn set(ids: &[&str]) -> HashSet<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn match_nodes_ignores_case_and_blank_queries() {
    let nodes = [
        node("1", "Rust", 0),
        node("2", "Kubernetes", 0),
        node("3", "rusty pipelines", 0),
    ];
    assert_eq!(match_nodes(&nodes, "rust"), set(&["1", "3"]));
    assert_eq!(match_nodes(&nodes, "KUBER"), set(&["2"]));
    for q in ["", "   ", "nope"] {
        assert_eq!(match_nodes(&nodes, q).len(), 0);
    }
}

#[test]
fn remove_edge_matches_the_triple() {
    let d = GraphData {
        edges: vec![edge("a", "b", "related"), edge("a", "b", "deploys with")],
        ..GraphData::default()
    };
    let out = remove_edge_optimistic(&d, "a", "b", "related").expect("removed");
    assert_eq!(out.edges, [edge("a", "b", "deploys with")]);
    assert_eq!(remove_edge_optimistic(&d, "a", "b", "nope"), None);
    assert_eq!(remove_edge_optimistic(&d, "x", "y", "related"), None);
}

#[test]
fn add_edge_appends_and_dedups() {
    let d = GraphData {
        edges: vec![edge("a", "b", "related")],
        ..GraphData::default()
    };
    let added = add_edge_optimistic(&d, "b", "c", "related").expect("added");
    assert_eq!(
        added.edges,
        [edge("a", "b", "related"), edge("b", "c", "related")]
    );
    assert_eq!(add_edge_optimistic(&d, "a", "b", "related"), None);
}

#[test]
fn relation_label_defaults_to_related() {
    assert_eq!(resolve_relation_label(Some("deploys with")), "deploys with");
    assert_eq!(resolve_relation_label(Some("  used for  ")), "used for");
    for raw in [Some(""), Some("   "), None] {
        assert_eq!(resolve_relation_label(raw), "related");
    }
}

#[test]
fn fit_shrinks_a_large_graph_and_centers() {
    let b = FitBox {
        min_x: -2000.0,
        min_y: -1500.0,
        max_x: 2000.0,
        max_y: 1500.0,
    };
    let t = fit_transform(b, 800.0, 600.0, FitOpts::default()).expect("viewport has a size");
    assert!(t.sc < 0.4 && t.sc > 0.05);
    assert!(close(t.tx, 400.0) && close(t.ty, 300.0));
    assert!(4000.0 * t.sc <= 800.0 && 3000.0 * t.sc <= 600.0);
}

#[test]
fn fit_clamps_and_refuses_an_empty_viewport() {
    let tiny = FitBox {
        min_x: -10.0,
        min_y: -10.0,
        max_x: 10.0,
        max_y: 10.0,
    };
    let t = fit_transform(tiny, 800.0, 600.0, FitOpts::default()).expect("viewport has a size");
    assert!(close(t.sc, 1.5));
    assert_eq!(fit_transform(tiny, 0.0, 0.0, FitOpts::default()), None);
    assert_eq!(
        fit_transform(tiny, f64::NAN, 600.0, FitOpts::default()),
        None
    );
}

#[test]
fn frame_work_idles_and_stops() {
    let f = |sim_active, calm, parity| {
        frame_work(FrameInputs {
            sim_active,
            easing: false,
            calm,
            parity,
        })
    };
    let moving = f(true, false, 1);
    assert!(moving.layout && moving.particles && !moving.stop);
    let halted = f(false, true, 0);
    assert!(halted.stop && !halted.layout && !halted.particles);
    let even = f(false, false, 0);
    let odd = f(false, false, 1);
    assert!(!even.layout && even.particles && !even.stop);
    assert!(!odd.layout && !odd.particles);
}

fn graph() -> GraphData {
    let fact = |id: &str, entity: &str| Fact {
        id: id.into(),
        entity_id: entity.into(),
    };
    GraphData {
        nodes: vec![node("n1", "Rust", 2), node("n2", "Vim", 1)],
        edges: vec![edge("n1", "n2", "related")],
        facts: vec![fact("f1", "n1"), fact("f2", "n1"), fact("f3", "n2")],
    }
}

#[test]
fn forget_one_of_several_keeps_the_node() {
    let (data, removed) = apply_forget(&graph(), "f1");
    assert_eq!(removed, None);
    assert_eq!(
        data.facts.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(),
        ["f2", "f3"]
    );
    assert_eq!(data.nodes[0].count, 1);
    assert_eq!(data.edges.len(), 1);
}

#[test]
fn forget_the_last_fact_drops_node_and_edges() {
    let (data, removed) = apply_forget(&graph(), "f3");
    assert_eq!(removed.as_deref(), Some("n2"));
    assert_eq!(data.nodes, [node("n1", "Rust", 2)]);
    assert_eq!(data.edges.len(), 0);
}

#[test]
fn forget_unknown_is_a_no_op() {
    assert_eq!(apply_forget(&graph(), "nope"), (graph(), None));
}

#[test]
fn hit_test_picks_and_pairs() {
    let hit = |id: &str, x, r| HitNode {
        id: id.into(),
        x,
        y: 0.0,
        r,
    };
    let nodes = [hit("a", 0.0, 10.0), hit("b", 100.0, 8.0)];
    assert_eq!(node_at_point(&nodes, 3.0, 4.0, None).as_deref(), Some("a"));
    assert_eq!(
        node_at_point(&nodes, 100.0, 0.0, None).as_deref(),
        Some("b")
    );
    assert_eq!(node_at_point(&nodes, 50.0, 0.0, None), None);
    assert_eq!(node_at_point(&nodes, 3.0, 4.0, Some("a")), None);

    let picks = toggle_pick(&toggle_pick(&[], "a"), "b");
    assert_eq!(picks, strings(&["a", "b"]));
    assert_eq!(toggle_pick(&picks, "a"), strings(&["b"]));

    let pairs = chain_pairs(&strings(&["a", "b", "c"]));
    assert_eq!(
        pairs,
        [
            ("a".to_owned(), "b".to_owned()),
            ("b".to_owned(), "c".to_owned())
        ]
    );
    assert_eq!(chain_pairs(&strings(&["a"])).len(), 0);
    assert_eq!(chain_pairs(&[]).len(), 0);
}

fn body(x: f64, y: f64, r: f64) -> SimBody {
    SimBody {
        x,
        y,
        vx: 0.0,
        vy: 0.0,
        r,
    }
}

fn cloud(n: u32) -> Vec<SimBody> {
    (0..n)
        .map(|i| {
            let a = f64::from(i) * 2.4;
            body(
                300.0 + a.cos() * f64::from(40 + (i % 9) * 6),
                300.0 + a.sin() * f64::from(40 + (i % 7) * 6),
                8.0,
            )
        })
        .collect()
}

#[test]
fn overlapping_bodies_repel() {
    let mut b = [body(300.0, 300.0, 8.0), body(302.0, 300.0, 8.0)];
    step_forces(&mut b, &[], 300.0, 300.0, 0, None);
    assert!(b[0].x < b[1].x && b[1].x - b[0].x > 2.0);
    assert!(b.iter().all(|b| b.x.is_finite() && b.vx.is_finite()));
}

#[test]
fn spring_pulls_linked_bodies_together() {
    let mut b = [body(0.0, 300.0, 8.0), body(600.0, 300.0, 8.0)];
    step_forces(&mut b, &[(0, 1)], 300.0, 300.0, 200, None);
    assert!(b[1].x - b[0].x < 600.0);
}

#[test]
fn held_body_does_not_move() {
    let mut b = [body(300.0, 300.0, 8.0), body(304.0, 300.0, 8.0)];
    step_forces(&mut b, &[], 300.0, 300.0, 0, Some(0));
    assert!(close(b[0].x, 300.0) && close(b[0].vx, 0.0));
    assert!(!close(b[1].x, 304.0));
}

#[test]
fn energy_is_zero_only_when_nothing_moved() {
    assert!(close(step_forces(&mut [], &[], 300.0, 300.0, 0, None), 0.0));
    assert!(step_forces(&mut cloud(12), &[], 300.0, 300.0, 0, None) > 0.0);
}

fn opts(frames: u32, deadline_ms: f64) -> PresettleOpts {
    PresettleOpts {
        settle: 480,
        frames,
        deadline_ms,
    }
}

#[test]
fn presettle_reaches_rest_before_the_budget() {
    let mut b = cloud(150);
    let frames = presettle(&mut b, &[], 300.0, 300.0, opts(0, 60_000.0), &mut || 0.0);
    assert!(frames < 480);
    assert!(step_forces(&mut b, &[], 300.0, 300.0, 480, None) < 150.0 * KE_REST * 2.0);
    assert!(b.iter().all(|b| b.x.is_finite() && b.y.is_finite()));
}

#[test]
fn presettle_is_deterministic() {
    let (mut a, mut b) = (cloud(40), cloud(40));
    for bodies in [&mut a, &mut b] {
        presettle(
            bodies,
            &[(0, 1), (1, 2)],
            300.0,
            300.0,
            opts(0, 60_000.0),
            &mut || 0.0,
        );
    }
    assert_eq!(a, b);
}

#[test]
fn presettle_stops_at_the_deadline() {
    let mut t = 0.0;
    let frames = presettle(
        &mut cloud(30),
        &[],
        300.0,
        300.0,
        opts(0, 250.0),
        &mut || {
            t += 100.0;
            t
        },
    );
    assert!(frames <= 4, "{frames}");
}

#[test]
fn late_restart_still_moves_new_bodies() {
    let mut b = cloud(10);
    b.extend([body(300.0, 300.0, 8.0), body(301.0, 300.0, 8.0)]);
    presettle(&mut b, &[], 300.0, 300.0, opts(320, 60_000.0), &mut || 0.0);
    assert!(!close(b[10].x, 300.0) || !close(b[11].x, 301.0));
}

#[test]
fn seed_order_is_component_bfs_then_unlinked() {
    let order = seed_order(7, &[(0, 1), (1, 2), (3, 4)], &[1, 2, 1, 1, 1, 0, 0]);
    assert_eq!(order.len(), 7);
    assert_eq!(order[0], 1);
    let part = |r: std::ops::Range<usize>| order[r].iter().copied().collect::<HashSet<_>>();
    assert_eq!(part(0..3), HashSet::from([0, 1, 2]));
    assert_eq!(part(3..5), HashSet::from([3, 4]));
    assert_eq!(part(5..7), HashSet::from([5, 6]));
}

#[test]
fn seed_order_ignores_bad_springs_and_long_chains() {
    assert_eq!(seed_order(3, &[(0, 0), (1, 9)], &[0, 0, 0]).len(), 3);
    let chain: Vec<_> = (0..19_999).map(|i| (i, i + 1)).collect();
    assert_eq!(seed_order(20_000, &chain, &vec![1; 20_000]).len(), 20_000);
}

#[test]
fn stacked_bodies_are_not_flung() {
    let mut b = [
        body(300.0, 300.0, 8.0),
        body(300.01, 300.0, 8.0),
        body(300.0, 300.02, 8.0),
    ];
    step_forces(&mut b, &[], 300.0, 300.0, 0, None);
    assert!(b.iter().all(|b| b.vx.hypot(b.vy) <= MAX_SPEED + 1e-9));
}

#[test]
fn unlinked_body_is_pulled_harder() {
    let pull = |springs: &[(usize, usize)]| {
        let mut b = [
            body(0.0, 300.0, 8.0),
            body(1000.0, 300.0, 8.0),
            body(1072.0, 300.0, 8.0),
            body(0.0, 388.0, 8.0),
        ];
        step_forces(&mut b, springs, 500.0, 300.0, 200, None);
        b[0].vx
    };
    const { assert!(ISOLATE_GRAVITY > 1.0, "isolates must be pulled harder") };
    assert!(pull(&[(1, 2)]) > pull(&[(1, 2), (0, 3)]));
}

#[test]
fn big_cold_mount_stays_readable() {
    let n: usize = 600;
    let mut springs = Vec::new();
    let mut counts = vec![0_u64; n];
    for i in 1..480_usize {
        let h = (i * 7919) % (i * i);
        let root = if (i * 7919) % i == 0 { 0 } else { h.isqrt() };
        let to = root.min(i - 1);
        springs.push((i, to));
        counts[i] += 1;
        counts[to] += 1;
    }
    let mut bodies = vec![SimBody::default(); n];
    for (k, idx) in seed_order(n, &springs, &counts).into_iter().enumerate() {
        let (x, y) = spiral_point(k, 450.0, 375.0, SEED_SPACING);
        let grow = f64::from(u32::try_from(counts[idx]).expect("small")) * 2.5;
        bodies[idx] = body(x, y, 7.0 + grow.min(15.0));
    }
    let mut t = 0.0;
    presettle(
        &mut bodies,
        &springs,
        450.0,
        375.0,
        opts(0, 60.0),
        &mut || {
            t += 1.0;
            t
        },
    );
    let bx = robust_box(&bodies, 0.02, 24.0).expect("bodies");
    let fit = fit_transform(bx, 900.0, 750.0, FitOpts::default()).expect("viewport has a size");
    assert!(fit.sc > 0.3, "{}", fit.sc);
    assert!(
        bodies
            .iter()
            .all(|b| (b.x - 450.0).hypot(b.y - 375.0) < 3000.0)
    );
}

#[test]
fn robust_box_ignores_stragglers_in_big_graphs() {
    let mut big: Vec<_> = (0..100_u32)
        .map(|i| body(f64::from(i % 10 * 10), f64::from(i / 10 * 10), 5.0))
        .collect();
    big.push(body(50_000.0, 50_000.0, 5.0));
    assert!(robust_box(&big, 0.02, 0.0).expect("bodies").max_x < 200.0);
    let small = [body(0.0, 0.0, 5.0), body(1000.0, 10.0, 5.0)];
    let want = FitBox {
        min_x: -5.0,
        min_y: -5.0,
        max_x: 1005.0,
        max_y: 15.0,
    };
    assert_eq!(robust_box(&small, 0.02, 0.0), Some(want));
    assert_eq!(robust_box(&[], 0.02, 24.0), None);
}

#[test]
fn zoom_lod_caps_growth() {
    assert!(zoom_lod(LABEL_ALL_SCALE).all_labels);
    let near = zoom_lod(1.4);
    assert!(near.all_labels && close(near.label_scale, 1.0) && close(near.node_grow, 1.0));
    let far = zoom_lod(0.3);
    assert!(!far.all_labels);
    assert!(far.label_scale > 1.0 && far.label_scale <= 2.6);
    assert!(far.node_grow > 1.0 && far.node_grow <= 2.2);
    assert!(close(zoom_lod(0.01).label_scale, 2.6));
}

#[test]
fn hubs_are_the_busiest() {
    let nodes: Vec<_> = (0..1000).map(|i| node(&format!("n{i}"), "", i)).collect();
    let hubs = hub_ids(&nodes);
    assert_eq!(hubs.len(), 30);
    assert!(hubs.contains("n999") && !hubs.contains("n0"));
    assert_eq!(hub_ids(&nodes[..5]).len(), 5);
}
