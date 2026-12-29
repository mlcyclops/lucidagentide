// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Spec as the Builder edits it (`desktop/renderer/agent_builder.ts` pure parts and
//! the workflow half of `harness/agent/spec.ts` `validateSpec`). The spec stays a JSON value so
//! fields this screen does not show (persona, secrets, provisioning) round-trip untouched.

use serde_json::{Value, json};

/// `NODE_KINDS` with their `kindLabel`.
pub(crate) const NODE_KINDS: [(&str, &str); 5] = [
    ("prompt", "Prompt"),
    ("tool", "Tool"),
    ("subagent", "Sub-agent"),
    ("approval", "Approval"),
    ("branch", "Branch"),
];

/// `kindLabel`; an unknown kind shows as written.
pub(crate) fn kind_label(kind: &str) -> &str {
    NODE_KINDS
        .iter()
        .find(|k| k.0 == kind)
        .map_or(kind, |k| k.1)
}

/// `TOOL_CATALOG`: the omp tools a built agent can call.
pub(crate) const TOOL_CATALOG: [(&str, &str); 17] = [
    ("read", "Read files, directories, and URLs"),
    ("write", "Create or overwrite a file"),
    ("edit", "Surgical text edits in an existing file"),
    ("search", "Regex search across file contents"),
    ("find", "Find files by name or glob"),
    ("ast_grep", "Structural (AST) code search"),
    ("ast_edit", "Structural (AST) codemods"),
    ("lsp", "Code intelligence: definitions, references, rename"),
    ("bash", "Run shell commands (under the security gate)"),
    ("eval", "Run code in a persistent kernel"),
    ("web_search", "Search the web"),
    ("browser", "Drive a real browser tab"),
    ("github", "GitHub repos, issues, and pull requests"),
    ("inspect_image", "Analyze an image with a vision model"),
    ("generate_image", "Generate or edit an image"),
    ("tts", "Generate speech audio from text"),
    ("codegraph_query", "Query the workspace code graph"),
];

/// `agentInterviewPrompt`: the `/agent` kickoff text.
#[must_use]
pub fn agent_interview_prompt(description: &str) -> String {
    let desc = description.trim();
    let lines = [
        "I want to build a reusable AGENT using LUCID's Agent Builder. Please run the \"what kind of agent do you want to build\" interview with me, step by step:".to_owned(),
        if desc.is_empty() { String::new() } else { format!("\nWhat I have in mind: {desc}") },
        "\n1. Ask what the agent should DO: its goal and the ordered steps of its workflow.".into(),
        "2. Ask which tools it needs and which websites / APIs it must reach.".into(),
        "3. Ask which CREDENTIALS it needs, but declare each by NAME only (e.g. SALESFORCE_API_TOKEN). NEVER ask me for a password, API key, or token VALUE; I add values in the Secrets & connections panel, which stores them in the encrypted vault.".into(),
        "4. If I don't know how to obtain a credential, read the vendor's official docs and walk me through generating it.".into(),
        "Keep each step short and ask ONE thing at a time. Once we've agreed on the plan, call the `agent_builder_open` tool to open it in the Agent Builder for me to review and confirm.".into(),
        if desc.is_empty() { "\nAsk your first question now: what should this agent do?".into() } else { "\nStart by briefly confirming my idea, then ask your first clarifying question.".into() },
    ];
    lines
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// `abOverflow`: toolbar indices that move into More, ascending; empty when all fit.
pub(crate) fn ab_overflow(
    widths: &[f32],
    avail: f32,
    more_w: f32,
    gap: f32,
    pinned: &[usize],
) -> Vec<usize> {
    let sum = |ix: &[usize]| {
        ix.iter().map(|&i| widths[i]).sum::<f32>()
            + gap * f32::from(u16::try_from(ix.len().saturating_sub(1)).unwrap_or(u16::MAX))
    };
    let mut kept: Vec<usize> = (0..widths.len()).collect();
    if sum(&kept) <= avail {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in (0..widths.len()).rev() {
        if sum(&kept) + gap + more_w <= avail {
            break;
        }
        if pinned.contains(&i) {
            continue;
        }
        kept.retain(|&k| k != i);
        out.insert(0, i);
    }
    out
}

/// The list at `key`, or an empty slice.
pub(crate) fn list<'a>(spec: &'a Value, key: &str) -> &'a [Value] {
    spec.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// A string field, or `""`.
pub(crate) fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// The allow-list.
pub(crate) fn tools(spec: &Value) -> Vec<&str> {
    list(spec, "tools")
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

/// `newCanvasSpec` (`emptySpec`): one prompt node named "Start". `nonce` stands in for the TS
/// random UUIDs; the engine re-validates ids on save.
pub(crate) fn new_spec(name: &str, now: i64, nonce: u64) -> Value {
    json!({
        "spec_id": format!("agent_{now:x}{nonce:x}"),
        "spec_version": 2,
        "name": name,
        "mode": "built-agent",
        "nodes": [{ "id": format!("n_{now:x}{nonce:x}"), "kind": "prompt", "label": "Start", "prompt": "" }],
        "edges": [],
        "tools": [],
        "egress": [],
        "selfEdit": "individual",
        "created_at": now,
        "updated_at": now,
    })
}

fn arr<'a>(spec: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    if !spec.get(key).is_some_and(Value::is_array) {
        spec[key] = json!([]);
    }
    match spec.get_mut(key) {
        Some(Value::Array(a)) => a,
        _ => unreachable!("set to an array above"),
    }
}

/// Adds a node of `kind` with a fresh id and returns that id (`addAbNode`).
pub(crate) fn add_node(spec: &mut Value, kind: &str, id: String) -> String {
    let mut n = json!({ "id": id, "kind": kind, "label": format!("New {kind}") });
    if kind == "prompt" {
        n["prompt"] = json!("");
    }
    arr(spec, "nodes").push(n);
    id
}

/// Adds a step edge, unless it is a self-loop or already there.
pub(crate) fn add_edge(spec: &mut Value, from: &str, to: &str, id: &str) {
    let dup = list(spec, "edges")
        .iter()
        .any(|e| text(e, "from") == from && text(e, "to") == to);
    if from != to && !dup {
        arr(spec, "edges").push(json!({ "id": id, "from": from, "to": to }));
    }
}

/// Removes a node and its edges.
pub(crate) fn delete_node(spec: &mut Value, id: &str) {
    arr(spec, "nodes").retain(|n| text(n, "id") != id);
    arr(spec, "edges").retain(|e| text(e, "from") != id && text(e, "to") != id);
}

/// Removes `tool` from the allow-list; returns how many tool steps still use it.
pub(crate) fn remove_tool(spec: &mut Value, tool: &str) -> usize {
    arr(spec, "tools").retain(|t| t.as_str() != Some(tool));
    list(spec, "nodes")
        .iter()
        .filter(|n| text(n, "kind") == "tool" && text(n, "tool") == tool)
        .count()
}

/// Adds `tool` to the allow-list when absent.
pub(crate) fn add_tool(spec: &mut Value, tool: &str) {
    if !tools(spec).contains(&tool) {
        arr(spec, "tools").push(json!(tool));
    }
}

/// The mutable node with `id`.
pub(crate) fn node_mut<'a>(spec: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    arr(spec, "nodes").iter_mut().find(|n| text(n, "id") == id)
}

/// `saveErrors`: the workflow half of `validateSpec` (name, nodes, edges, tool allow-list,
/// branches, cycle, entry). Field-shape checks (mode, secrets, provisioning) stay with the engine,
/// which re-validates fail-closed on save.
pub(crate) fn save_errors(spec: &Value) -> Vec<String> {
    let mut errs = Vec::new();
    if text(spec, "name").trim().is_empty() {
        errs.push("name must be a non-empty string".to_owned());
    }
    let tools = tools(spec);
    let nodes = list(spec, "nodes");
    let mut ids: Vec<&str> = Vec::new();
    if nodes.is_empty() {
        errs.push("nodes must be a non-empty array".into());
    }
    for (i, n) in nodes.iter().enumerate() {
        let id = text(n, "id");
        if id.is_empty() {
            errs.push(format!("nodes[{i}].id must be a non-empty string"));
        } else if ids.contains(&id) {
            errs.push(format!("duplicate node id: {id}"));
        } else {
            ids.push(id);
        }
        if !NODE_KINDS.iter().any(|k| k.0 == text(n, "kind")) {
            errs.push(format!(
                "nodes[{i}].kind must be one of: prompt, tool, subagent, approval, branch"
            ));
        }
        if text(n, "label").trim().is_empty() {
            errs.push(format!("nodes[{i}].label must be a non-empty string"));
        }
        if text(n, "kind") == "tool" {
            let t = text(n, "tool");
            if t.trim().is_empty() {
                errs.push(format!("nodes[{i}] (tool) must name a tool"));
            } else if !tools.contains(&t) {
                errs.push(format!("tool node \"{t}\" is not in the tools allow-list"));
            }
        }
        if let Some(t) = n.get("timeoutMs").and_then(Value::as_f64)
            && !(5_000.0..=600_000.0).contains(&t)
        {
            errs.push(format!("nodes[{i}].timeoutMs must be 5000..600000"));
        }
    }
    let edges = list(spec, "edges");
    for (i, e) in edges.iter().enumerate() {
        let (f, t) = (text(e, "from"), text(e, "to"));
        if !ids.contains(&f) {
            errs.push(format!("edges[{i}].from is not an existing node id"));
        }
        if !ids.contains(&t) {
            errs.push(format!("edges[{i}].to is not an existing node id"));
        }
        if !f.is_empty() && f == t {
            errs.push(format!("edges[{i}] is a self-loop ({f})"));
        }
    }
    for n in nodes.iter().filter(|n| text(n, "kind") == "branch") {
        let outs = edges
            .iter()
            .filter(|e| text(e, "from") == text(n, "id"))
            .count();
        if outs < 2 {
            let name = Some(text(n, "label"))
                .filter(|l| !l.is_empty())
                .unwrap_or(text(n, "id"));
            errs.push(format!(
                "branch node \"{name}\" needs at least two outgoing edges"
            ));
        }
    }
    if errs.is_empty() && has_cycle(&ids, edges) {
        errs.push("workflow must be acyclic (v1 is a DAG); a cycle was found".into());
    }
    if errs.is_empty()
        && ids
            .iter()
            .all(|id| edges.iter().any(|e| text(e, "to") == *id))
    {
        errs.push("workflow has no entry node (every node has an incoming edge)".into());
    }
    errs
}

fn has_cycle(ids: &[&str], edges: &[Value]) -> bool {
    // Kahn: a node set that never drains has a cycle.
    let mut indeg: Vec<usize> = ids
        .iter()
        .map(|id| edges.iter().filter(|e| text(e, "to") == *id).count())
        .collect();
    let mut queue: Vec<usize> = (0..ids.len()).filter(|&i| indeg[i] == 0).collect();
    let mut seen = 0;
    while let Some(i) = queue.pop() {
        seen += 1;
        for e in edges.iter().filter(|e| text(e, "from") == ids[i]) {
            if let Some(j) = ids.iter().position(|id| *id == text(e, "to")) {
                indeg[j] -= 1;
                if indeg[j] == 0 {
                    queue.push(j);
                }
            }
        }
    }
    seen < ids.len()
}

/// The canvas edge text (`specToGraphData`): the choice name, else "then".
pub(crate) fn edge_label(e: &Value) -> &str {
    Some(text(e, "label").trim())
        .filter(|l| !l.is_empty())
        .unwrap_or("then")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_matches_ts_cases() {
        assert_eq!(
            ab_overflow(&[50.0; 3], 300.0, 30.0, 6.0, &[]),
            Vec::<usize>::new()
        );
        assert_eq!(ab_overflow(&[50.0; 5], 200.0, 30.0, 6.0, &[]), [3, 4]);
        assert_eq!(ab_overflow(&[50.0; 5], 200.0, 30.0, 6.0, &[4]), [2, 3]);
        assert_eq!(ab_overflow(&[50.0; 3], 10.0, 30.0, 6.0, &[1]), [0, 2]);
    }

    #[test]
    fn fresh_spec_is_valid_and_cycles_are_not() {
        let mut s = new_spec("New agent", 1, 1);
        assert_eq!(save_errors(&s), Vec::<String>::new());
        let start = text(&list(&s, "nodes")[0], "id").to_owned();
        let b = add_node(&mut s, "approval", "b".into());
        add_edge(&mut s, &start, &b, "e1");
        add_edge(&mut s, &b, &start, "e2");
        assert_eq!(
            save_errors(&s),
            ["workflow must be acyclic (v1 is a DAG); a cycle was found"]
        );
        delete_node(&mut s, &b);
        assert_eq!(list(&s, "edges").len(), 0, "edges go with the node");
    }

    #[test]
    fn tool_steps_need_allow_listed_tools_and_branches_two_paths() {
        let mut s = new_spec("A", 1, 1);
        let t = add_node(&mut s, "tool", "t".into());
        if let Some(n) = node_mut(&mut s, &t) {
            n["tool"] = json!("bash");
        }
        add_node(&mut s, "branch", "br".into());
        let e = save_errors(&s);
        assert!(e.contains(&"tool node \"bash\" is not in the tools allow-list".to_owned()));
        assert!(
            e.contains(&"branch node \"New branch\" needs at least two outgoing edges".to_owned())
        );
        add_tool(&mut s, "bash");
        assert_eq!(remove_tool(&mut s, "bash"), 1);
    }

    #[test]
    fn interview_prompt_mentions_the_idea() {
        assert!(
            agent_interview_prompt("  triage mail ").contains("\nWhat I have in mind: triage mail")
        );
        assert!(agent_interview_prompt("").ends_with("what should this agent do?"));
    }
}
