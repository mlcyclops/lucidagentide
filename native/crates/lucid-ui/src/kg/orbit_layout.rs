// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Dependency layers, deterministic 3D placement and lineage for the orbit view.
//!
//! Port of `desktop/renderer/kg_orbit_layout.ts` (ADR-0470). `from` depends on `to`.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, TAU};

/// A node to place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrbitInNode {
    /// Id.
    pub id: String,
    /// Kind (sector).
    pub kind: String,
    /// Degree or mention count.
    pub count: u64,
}

/// `from` depends on `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrbitInEdge {
    /// Dependent.
    pub from: String,
    /// Dependency.
    pub to: String,
}

/// A placed node.
#[derive(Debug, Clone, PartialEq)]
pub struct OrbitPoint {
    /// Id.
    pub id: String,
    /// Kind.
    pub kind: String,
    /// In `[-1, 1]`.
    pub x: f64,
    /// In `[0, 1]`: layer over the deepest layer.
    pub y: f64,
    /// In `[-1, 1]`.
    pub z: f64,
    /// Dependency layer.
    pub layer: usize,
    /// Strongly-connected component.
    pub comp: usize,
    /// Count over the largest count.
    pub c: f64,
}

/// The placed graph.
#[derive(Debug, Clone, PartialEq)]
pub struct OrbitLayout {
    /// Same order as the input.
    pub points: Vec<OrbitPoint>,
    /// Id to index in `points`.
    pub index: HashMap<String, usize>,
    /// `i` depends on `out[i]` (deduplicated, no self loops).
    pub out: Vec<Vec<usize>>,
    /// `inn[i]` depend on `i`.
    pub inn: Vec<Vec<usize>>,
    /// Number of layers.
    pub layers: usize,
    /// `(kind, nodes)` by count descending, then name.
    pub kinds: Vec<(String, usize)>,
}

/// FNV-1a 32-bit over the UTF-16 code units of `s`.
pub fn hash32(s: &str) -> u32 {
    s.encode_utf16().fold(0x811c_9dc5, |h, unit| {
        (h ^ u32::from(unit)).wrapping_mul(0x0100_0193)
    })
}

/// Deterministic value in `[0, 1)` for `(id, salt)`.
pub fn jitter(id: &str, salt: u32) -> f64 {
    // mulberry32 seeded from the id hash
    let mut t = hash32(id).wrapping_add(salt.wrapping_add(1).wrapping_mul(0x6d2b_79f5));
    t = (t ^ (t >> 15)).wrapping_mul(t | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
    f64::from(t ^ (t >> 14)) / 4_294_967_296.0
}

/// Iterative Tarjan: `(component of each node, component count)`. Dependencies are numbered first.
pub fn sccs(out: &[Vec<usize>]) -> (Vec<usize>, usize) {
    const UNSET: usize = usize::MAX;
    let n = out.len();
    let mut index = vec![UNSET; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut comp = vec![UNSET; n];
    let mut edge_at = vec![0; n];
    let mut stack = Vec::new();
    let mut call = Vec::new();
    let (mut next, mut count) = (0, 0);
    for s in 0..n {
        if index[s] != UNSET {
            continue;
        }
        (index[s], low[s], on_stack[s]) = (next, next, true);
        next += 1;
        stack.push(s);
        call.push(s);
        while let Some(&v) = call.last() {
            if let Some(&w) = out[v].get(edge_at[v]) {
                edge_at[v] += 1;
                if index[w] == UNSET {
                    (index[w], low[w], on_stack[w]) = (next, next, true);
                    next += 1;
                    stack.push(w);
                    call.push(w);
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            call.pop();
            if let Some(&u) = call.last() {
                low[u] = low[u].min(low[v]);
            }
            if low[v] == index[v] {
                while let Some(w) = stack.pop() {
                    on_stack[w] = false;
                    comp[w] = count;
                    if w == v {
                        break;
                    }
                }
                count += 1;
            }
        }
    }
    (comp, count)
}

/// `(layer, component)` per node on the condensation.
pub fn layers_of(out: &[Vec<usize>]) -> (Vec<usize>, Vec<usize>) {
    let n = out.len();
    let (comp, count) = sccs(out);
    // Bucket nodes by component so components finish in ascending (dependencies-first) order.
    let mut head = vec![None; count];
    let mut link = vec![None; n];
    for (v, &c) in comp.iter().enumerate() {
        link[v] = head[c].replace(v);
    }
    let mut comp_layer = vec![0; count];
    for c in 0..count {
        let mut best = 0;
        let mut member = head[c];
        while let Some(v) = member {
            for &w in &out[v] {
                if comp[w] != c {
                    best = best.max(comp_layer[comp[w]] + 1);
                }
            }
            member = link[v];
        }
        comp_layer[c] = best;
    }
    (comp.iter().map(|&c| comp_layer[c]).collect(), comp)
}

/// Breadth-first closure from `start` along `adj`, in visit order, without `start`.
///
/// # Panics
/// When `start` is not an index of `adj`.
pub fn lineage(start: usize, adj: &[Vec<usize>]) -> Vec<usize> {
    let mut seen = vec![false; adj.len()];
    seen[start] = true;
    let mut order = Vec::new();
    let mut v = start;
    let mut read = 0;
    loop {
        for &w in &adj[v] {
            if !seen[w] {
                seen[w] = true;
                order.push(w);
            }
        }
        let Some(&next) = order.get(read) else {
            return order;
        };
        v = next;
        read += 1;
    }
}

/// The sub-sector of a node: the file of `file#symbol`, a path's directory, else the kind.
pub fn group_of<'a>(id: &'a str, kind: &'a str) -> &'a str {
    match id.find('#') {
        Some(hash) if hash > 0 => &id[..hash],
        _ => match id.rfind('/') {
            Some(slash) if slash > 0 => &id[..slash],
            _ => kind,
        },
    }
}

/// Node and layer counts stay far below `u32::MAX`; larger ones saturate.
fn float(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Mention counts, saturating like [`float`].
fn float_u64(n: u64) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Entries by count descending, then name.
fn by_size<'a>(entries: impl Iterator<Item = (&'a str, usize)>) -> Vec<(&'a str, usize)> {
    let mut sorted: Vec<_> = entries.collect();
    sorted.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    sorted
}

/// Proportional angular spans `(name, start, width)`, laid end to end from `start`.
fn spans<'a>(
    sorted: &[(&'a str, usize)],
    start: f64,
    total: f64,
) -> impl Iterator<Item = (&'a str, f64, f64)> {
    let sum = float(sorted.iter().map(|e| e.1).sum::<usize>().max(1));
    sorted.iter().scan(start, move |a, &(name, count)| {
        let (a0, span) = (*a, total * float(count) / sum);
        *a += span;
        Some((name, a0, span))
    })
}

/// Places every node; coordinates per id do not depend on input order.
pub fn orbit_layout(nodes: &[OrbitInNode], edges: &[OrbitInEdge]) -> OrbitLayout {
    let index: HashMap<String, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, nd)| (nd.id.clone(), i))
        .collect();
    let mut out = vec![Vec::new(); nodes.len()];
    let mut inn = vec![Vec::new(); nodes.len()];
    let mut seen = HashSet::with_capacity(edges.len());
    for e in edges {
        if let (Some(&a), Some(&b)) = (index.get(&e.from), index.get(&e.to))
            && a != b
            && seen.insert((a, b))
        {
            out[a].push(b);
        }
    }
    for (v, ws) in out.iter().enumerate() {
        for &w in ws {
            inn[w].push(v);
        }
    }
    let (layer, comp) = layers_of(&out);
    let max_layer = layer.iter().copied().max().unwrap_or(0);
    let max_count = nodes.iter().map(|nd| nd.count).max().unwrap_or(0);

    // Kind sectors (proportional to count), then directory/file sub-sectors inside each kind.
    let mut group_count: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    for nd in nodes {
        *group_count
            .entry(&nd.kind)
            .or_default()
            .entry(group_of(&nd.id, &nd.kind))
            .or_default() += 1;
    }
    let kind_count = by_size(
        group_count
            .iter()
            .map(|(&kind, groups)| (kind, groups.values().sum())),
    );
    let mut group_span = HashMap::with_capacity(kind_count.len());
    for (kind, a0, span) in spans(&kind_count, -FRAC_PI_2, TAU) {
        let pad = (span * 0.08).min(0.12); // a visible gap between neighboring kinds
        let groups = by_size(group_count[kind].iter().map(|(&g, &c)| (g, c)));
        for (group, a0, span) in spans(&groups, a0 + pad / 2.0, (span - pad).max(0.0)) {
            group_span.insert((kind, group), (a0, span));
        }
    }

    let points = nodes
        .iter()
        .enumerate()
        .map(|(i, nd)| {
            let y = if max_layer > 0 {
                float(layer[i]) / float(max_layer)
            } else {
                0.5
            };
            let (a0, span) = group_span[&(nd.kind.as_str(), group_of(&nd.id, &nd.kind))];
            let theta = a0 + span * (0.1 + 0.8 * jitter(&nd.id, 1));
            let r = (0.25 + 0.65 * y + 0.1 * (jitter(&nd.id, 2) - 0.5)).min(0.98);
            OrbitPoint {
                id: nd.id.clone(),
                kind: nd.kind.clone(),
                x: r * theta.cos(),
                y,
                z: r * theta.sin(),
                layer: layer[i],
                comp: comp[i],
                c: if max_count > 0 {
                    float_u64(nd.count) / float_u64(max_count)
                } else {
                    0.0
                },
            }
        })
        .collect();
    OrbitLayout {
        points,
        index,
        out,
        inn,
        layers: max_layer + 1,
        kinds: kind_count
            .into_iter()
            .map(|(kind, count)| (kind.to_owned(), count))
            .collect(),
    }
}
