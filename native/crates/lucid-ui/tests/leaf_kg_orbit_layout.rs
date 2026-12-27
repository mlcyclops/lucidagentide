// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/renderer/kg_orbit_layout.test.ts`; reference values from the TypeScript.

use std::collections::HashMap;

use lucid_ui::kg::orbit_layout::{
    OrbitInEdge, OrbitInNode, group_of, hash32, jitter, layers_of, lineage, orbit_layout, sccs,
};

fn node(id: &str, kind: &str, count: u64) -> OrbitInNode {
    OrbitInNode {
        id: id.into(),
        kind: kind.into(),
        count,
    }
}

fn nodes(ids: &[&str]) -> Vec<OrbitInNode> {
    ids.iter().map(|id| node(id, "desktop", 1)).collect()
}

fn edges(pairs: &[(&str, &str)]) -> Vec<OrbitInEdge> {
    pairs
        .iter()
        .map(|(f, t)| OrbitInEdge {
            from: (*f).into(),
            to: (*t).into(),
        })
        .collect()
}

fn layer_by_id(n: &[OrbitInNode], e: &[OrbitInEdge]) -> HashMap<String, usize> {
    orbit_layout(n, e)
        .points
        .into_iter()
        .map(|p| (p.id, p.layer))
        .collect()
}

fn want(pairs: &[(&str, usize)]) -> HashMap<String, usize> {
    pairs.iter().map(|(id, l)| ((*id).to_owned(), *l)).collect()
}

// e -> a -> b <-> c -> d
fn fix() -> (Vec<OrbitInNode>, Vec<OrbitInEdge>) {
    (
        nodes(&["a", "b", "c", "d", "e"]),
        edges(&[("e", "a"), ("a", "b"), ("b", "c"), ("c", "b"), ("c", "d")]),
    )
}

#[test]
fn hash_and_jitter_match_typescript() {
    assert_eq!(hash32(""), 2_166_136_261);
    assert_eq!(hash32("a"), 3_826_002_220);
    assert_eq!(hash32("desktop/dev.ts"), 1_036_749_366);
    assert_eq!(hash32("\u{e9}"), 1_812_687_940);
    for (id, one, two) in [
        ("", 0.493_524_291_785_433_9, 0.774_024_883_517_995_5),
        ("a", 0.308_223_474_072_292_45, 0.366_860_759_910_196_07),
        (
            "desktop/dev.ts",
            0.339_144_499_972_462_65,
            0.563_776_133_581_996,
        ),
    ] {
        assert!((jitter(id, 1) - one).abs() < 1e-12, "{id}");
        assert!((jitter(id, 2) - two).abs() < 1e-12, "{id}");
    }
}

#[test]
fn placement_matches_typescript() {
    let l = orbit_layout(
        &[node("a", "k", 2), node("b", "k", 1)],
        &edges(&[("a", "b")]),
    );
    let expect = [
        (
            0.718_948_851_838_381_2,
            1.0,
            0.518_965_071_846_483_4,
            1,
            1,
            1.0,
        ),
        (
            0.145_471_267_218_933_33,
            0.0,
            0.150_948_731_507_174_78,
            0,
            0,
            0.5,
        ),
    ];
    for (p, (x, y, z, layer, comp, c)) in l.points.iter().zip(expect) {
        for (got, exp) in [(p.x, x), (p.y, y), (p.z, z), (p.c, c)] {
            assert!((got - exp).abs() < 1e-9, "{}: {got} != {exp}", p.id);
        }
        assert_eq!((p.layer, p.comp), (layer, comp));
    }
    assert_eq!(l.layers, 2);
}

#[test]
fn chain_climbs_one_layer_per_hop() {
    let got = layer_by_id(
        &nodes(&["app", "ui", "core", "util"]),
        &edges(&[("app", "ui"), ("ui", "core"), ("core", "util")]),
    );
    assert_eq!(
        got,
        want(&[("util", 0), ("core", 1), ("ui", 2), ("app", 3)])
    );
}

#[test]
fn cycle_shares_a_layer() {
    let (n, e) = fix();
    assert_eq!(
        layer_by_id(&n, &e),
        want(&[("d", 0), ("b", 1), ("c", 1), ("a", 2), ("e", 3)])
    );
}

#[test]
fn layer_is_the_longest_path() {
    let got = layer_by_id(
        &nodes(&["top", "mid", "base"]),
        &edges(&[("top", "base"), ("top", "mid"), ("mid", "base")]),
    );
    assert_eq!(got, want(&[("base", 0), ("mid", 1), ("top", 2)]));
}

#[test]
fn three_cycle_is_one_component() {
    let out = vec![vec![1], vec![2], vec![0], vec![]];
    let (comp, count) = sccs(&out);
    assert_eq!(count, 2);
    assert_eq!(comp[0], comp[1]);
    assert_eq!(comp[1], comp[2]);
    assert_ne!(comp[3], comp[0]);
    assert_eq!(layers_of(&out).0, [0, 0, 0, 0]);
}

#[test]
fn deep_chain_does_not_overflow() {
    let n = 50_000;
    let mut out: Vec<Vec<usize>> = (0..n)
        .map(|i| if i + 1 < n { vec![i + 1] } else { vec![] })
        .collect();
    assert_eq!(layers_of(&out).0[0], n - 1);
    out[n - 1] = vec![0];
    assert_eq!(sccs(&out).1, 1);
}

#[test]
fn self_loops_and_unknown_ids_are_ignored() {
    let got = layer_by_id(
        &nodes(&["a", "b"]),
        &edges(&[("a", "a"), ("a", "ghost"), ("a", "b")]),
    );
    assert_eq!(got, want(&[("a", 1), ("b", 0)]));
}

#[test]
fn groups_by_file_directory_or_kind() {
    assert_eq!(group_of("src/a.ts#foo", "function"), "src/a.ts");
    assert_eq!(
        group_of("desktop/renderer/app.ts", "desktop"),
        "desktop/renderer"
    );
    assert_eq!(group_of("Rust", "preference"), "preference");
}

fn repo() -> (Vec<OrbitInNode>, Vec<OrbitInEdge>) {
    let n = vec![
        node("desktop/renderer/app.ts", "desktop", 40),
        node("desktop/renderer/graph.ts", "desktop", 6),
        node("desktop/dev.ts", "desktop", 30),
        node("harness/contracts.ts", "harness", 25),
        node("harness/gate.ts", "harness", 8),
        node("tools/license_headers.ts", "tools", 1),
    ];
    let e = edges(&[
        ("desktop/renderer/app.ts", "desktop/renderer/graph.ts"),
        ("desktop/dev.ts", "harness/gate.ts"),
        ("harness/gate.ts", "harness/contracts.ts"),
        ("desktop/renderer/app.ts", "harness/contracts.ts"),
    ]);
    (n, e)
}

fn coords(n: &[OrbitInNode], e: &[OrbitInEdge]) -> HashMap<String, (f64, f64, f64, usize)> {
    orbit_layout(n, e)
        .points
        .into_iter()
        .map(|p| (p.id, (p.x, p.y, p.z, p.layer)))
        .collect()
}

#[test]
fn input_order_does_not_move_nodes() {
    let (mut n, mut e) = repo();
    let before = coords(&n, &e);
    n.reverse();
    e.reverse();
    assert_eq!(coords(&n, &e), before);
}

#[test]
fn coordinates_stay_in_range() {
    let (n, e) = repo();
    for p in orbit_layout(&n, &e).points {
        assert!(p.x.abs() <= 1.0 && p.z.abs() <= 1.0, "{}", p.id);
        assert!(
            (0.0..=1.0).contains(&p.y) && (0.0..=1.0).contains(&p.c),
            "{}",
            p.id
        );
    }
}

#[test]
fn height_follows_layer_and_funnel_widens() {
    let (n, e) = fix();
    let l = orbit_layout(&n, &e);
    let at = |id: &str| &l.points[l.index[id]];
    assert!(at("d").y.abs() < 1e-12);
    assert!((at("e").y - 1.0).abs() < 1e-12);
    assert!((at("b").y - at("c").y).abs() < 1e-12);
    assert!(at("e").x.hypot(at("e").z) > at("d").x.hypot(at("d").z));
}

#[test]
fn kinds_are_ordered_by_size() {
    let (n, e) = repo();
    let got = orbit_layout(&n, &e).kinds;
    assert_eq!(
        got,
        [
            ("desktop".to_owned(), 3),
            ("harness".to_owned(), 2),
            ("tools".to_owned(), 1)
        ]
    );
}

#[derive(Clone, Copy)]
enum Dir {
    Up,
    Down,
}

fn ids(start: &str, dir: Dir) -> Vec<String> {
    let (n, e) = fix();
    let l = orbit_layout(&n, &e);
    let adj = match dir {
        Dir::Up => &l.out,
        Dir::Down => &l.inn,
    };
    lineage(l.index[start], adj)
        .into_iter()
        .map(|i| l.points[i].id.clone())
        .collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn lineage_upstream_and_downstream() {
    assert_eq!(sorted(ids("a", Dir::Up)), ["b", "c", "d"]);
    assert_eq!(sorted(ids("d", Dir::Down)), ["a", "b", "c", "e"]);
    assert_eq!(sorted(ids("c", Dir::Up)), ["b", "d"]);
    assert_eq!(sorted(ids("c", Dir::Down)), ["a", "b", "e"]);
    assert_eq!(ids("e", Dir::Down).len(), 0);
    assert_eq!(ids("d", Dir::Up).len(), 0);
}

#[test]
fn lineage_is_breadth_first() {
    assert_eq!(ids("e", Dir::Up), ["a", "b", "c", "d"]);
}
