// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The Agent Spec: its validator (`harness/agent/spec.ts`), the secret check (`secret_guard.ts`) and the text the
//! import gate scans (`import_gate.ts`). A spec stays the JSON value it came as, so what a file holds beside the
//! known fields is kept.

use std::collections::{HashMap, HashSet};

use lucid_session::util::{js_string, js_trim};
use lucid_skills::commands::secret_leaks;
use serde_json::{Map, Value};

use super::js::{entries, get, list, str_at, text_at};

const VERSIONS: [f64; 2] = [1.0, 2.0];
/// `SPEC_VERSION`, of a new spec.
pub(super) const VERSION: u8 = 2;
const MODES: [&str; 7] = [
    "plan",
    "build",
    "general",
    "subagent",
    "replay",
    "security-review",
    "built-agent",
];
const NODE_KINDS: [&str; 5] = ["prompt", "tool", "subagent", "approval", "branch"];
const SECRET_KINDS: [&str; 6] = ["jwt", "oauth", "saml", "pem", "apikey", "basic"];
const METHODS: [&str; 2] = ["user-input", "jit-ticket"];
const PROVIDERS: [(&str, &str); 5] = [
    ("vault", "vault:"),
    ("aws-sm", "aws:"),
    ("azure-kv", "azure:"),
    ("gcp-sm", "gcp:"),
    ("infisical", "infisical:"),
];
const RETRY_MAX: f64 = 3.0;
const TIMEOUT_MS: (f64, f64) = (5_000.0, 600_000.0);

/// `typeof v === "object" && v !== null`: an array is one, and has none of the fields.
fn object(value: &Value) -> bool {
    value.is_object() || value.is_array()
}

fn non_empty(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|s| !js_trim(s).is_empty())
}

fn one_of<'a>(value: Option<&'a Value>, set: &[&str]) -> Option<&'a str> {
    value.and_then(Value::as_str).filter(|s| set.contains(s))
}

/// A field that may be left out but is a string when it is there.
fn wrong_string(of: &Value, key: &str) -> bool {
    get(of, key).is_some_and(|v| !v.is_string())
}

fn strings(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().all(Value::is_string))
}

/// Whether the edges between `ids` have a cycle. Every edge is between two of them. Without recursion: a spec may
/// be a chain of any length.
fn has_cycle(ids: &[&str], edges: &[Value]) -> bool {
    let at: HashMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let mut next = vec![Vec::new(); ids.len()];
    let mut incoming = vec![0_usize; ids.len()];
    for edge in edges {
        if let (Some(&from), Some(&to)) = (
            str_at(edge, "from").and_then(|id| at.get(id)),
            str_at(edge, "to").and_then(|id| at.get(id)),
        ) {
            next[from].push(to);
            incoming[to] += 1;
        }
    }
    let mut ready: Vec<usize> = (0..ids.len()).filter(|&i| incoming[i] == 0).collect();
    let mut seen = 0;
    while let Some(node) = ready.pop() {
        seen += 1;
        for &to in &next[node] {
            incoming[to] -= 1;
            if incoming[to] == 0 {
                ready.push(to);
            }
        }
    }
    seen < ids.len()
}

fn check_secret(i: usize, secret: &Value, names: &mut HashSet<String>, errors: &mut Vec<String>) {
    match non_empty(get(secret, "name")).filter(|n| {
        n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    }) {
        None => errors.push(format!(
            "secrets[{i}].name must be a non-empty ref (letters/digits/_.-)"
        )),
        Some(name) => {
            if !names.insert(name.to_owned()) {
                errors.push(format!("duplicate secret ref: {name}"));
            }
        }
    }
    if one_of(get(secret, "kind"), &SECRET_KINDS).is_none() {
        errors.push(format!(
            "secrets[{i}].kind must be one of: {}",
            SECRET_KINDS.join(", ")
        ));
    }
    if get(secret, "value").is_some() || get(secret, "secret").is_some() {
        errors.push(format!(
            "secrets[{i}] must NOT carry a value \u{2014} secrets live in the vault"
        ));
    }
    let Some(how) = get(secret, "provisioning") else {
        return;
    };
    if !object(how) {
        errors.push(format!(
            "secrets[{i}].provisioning must be an object when present"
        ));
        return;
    }
    if one_of(get(how, "method"), &METHODS).is_none() {
        errors.push(format!(
            "secrets[{i}].provisioning.method must be one of: {}",
            METHODS.join(", ")
        ));
    }
    if wrong_string(how, "instructions") {
        errors.push(format!(
            "secrets[{i}].provisioning.instructions must be a string when present"
        ));
    }
    if get(how, "value").is_some() || get(how, "secret").is_some() {
        errors.push(format!("secrets[{i}].provisioning must NOT carry a value"));
    }
    if let Some(provider) = get(how, "provider") {
        check_provider(i, provider, errors);
    }
    if let Some(ticket) = get(how, "ticket") {
        if !object(ticket) {
            errors.push(format!(
                "secrets[{i}].provisioning.ticket must be an object when present"
            ));
            return;
        }
        if non_empty(get(ticket, "system")).is_none() {
            errors.push(format!(
                "secrets[{i}].provisioning.ticket.system must name the ticketing system"
            ));
        }
        if wrong_string(ticket, "rationale") {
            errors.push(format!(
                "secrets[{i}].provisioning.ticket.rationale must be a string when present"
            ));
        }
        if let Some(template) = get(ticket, "template")
            && !template
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string))
        {
            errors.push(format!(
                "secrets[{i}].provisioning.ticket.template must map field names to string values"
            ));
        }
    }
}

fn check_provider(i: usize, provider: &Value, errors: &mut Vec<String>) {
    if !object(provider) {
        errors.push(format!(
            "secrets[{i}].provisioning.provider must be an object when present"
        ));
        return;
    }
    let kind = str_at(provider, "kind");
    let Some((kind, scheme)) = PROVIDERS.into_iter().find(|(k, _)| Some(*k) == kind) else {
        errors.push(format!(
            "secrets[{i}].provisioning.provider.kind must be one of: {}",
            PROVIDERS.map(|p| p.0).join(", ")
        ));
        return;
    };
    match non_empty(get(provider, "ref")) {
        None => errors.push(format!(
            "secrets[{i}].provisioning.provider.ref must be a non-empty provider reference"
        )),
        Some(r) if !r.starts_with(scheme) => errors.push(format!(
            "secrets[{i}].provisioning.provider.ref must start with \"{scheme}\" for kind {kind}"
        )),
        Some(_) => {}
    }
}

fn check_node<'a>(
    i: usize,
    node: &'a Value,
    tools: Option<&Value>,
    ids: &mut Vec<&'a str>,
    seen: &mut HashSet<&'a str>,
    errors: &mut Vec<String>,
) {
    match non_empty(get(node, "id")) {
        None => errors.push(format!("nodes[{i}].id must be a non-empty string")),
        Some(id) => {
            if seen.insert(id) {
                ids.push(id);
            } else {
                errors.push(format!("duplicate node id: {id}"));
            }
        }
    }
    if one_of(get(node, "kind"), &NODE_KINDS).is_none() {
        errors.push(format!(
            "nodes[{i}].kind must be one of: {}",
            NODE_KINDS.join(", ")
        ));
    }
    if non_empty(get(node, "label")).is_none() {
        errors.push(format!("nodes[{i}].label must be a non-empty string"));
    }
    if str_at(node, "kind") == Some("tool") {
        match non_empty(get(node, "tool")) {
            None => errors.push(format!("nodes[{i}] (tool) must name a tool")),
            Some(tool) => {
                if tools
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.iter().any(|t| t.as_str() == Some(tool)))
                {
                    errors.push(format!(
                        "tool node \"{tool}\" is not in the tools allow-list"
                    ));
                }
            }
        }
    }
    if let Some(retry) = get(node, "retry") {
        if object(retry) {
            if !get(retry, "max")
                .and_then(Value::as_f64)
                .is_some_and(|n| n.fract() == 0.0 && (1.0..=RETRY_MAX).contains(&n))
            {
                errors.push(format!(
                    "nodes[{i}].retry.max must be an integer 1..{RETRY_MAX}"
                ));
            }
            if get(retry, "backoffMs").is_some_and(|v| v.as_f64().is_none_or(|n| n < 0.0)) {
                errors.push(format!(
                    "nodes[{i}].retry.backoffMs must be a non-negative number when present"
                ));
            }
        } else {
            errors.push(format!("nodes[{i}].retry must be an object when present"));
        }
    }
    let (least, most) = TIMEOUT_MS;
    if get(node, "timeoutMs")
        .is_some_and(|v| v.as_f64().is_none_or(|n| !(least..=most).contains(&n)))
    {
        errors.push(format!("nodes[{i}].timeoutMs must be {least}..{most}"));
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the checks of validateSpec, in its order"
)]
/// `validateSpec(input).errors`: empty for a valid spec.
pub(super) fn validate(input: Option<&Value>) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(s) = input.filter(|v| object(v)) else {
        errors.push("spec must be an object".to_owned());
        return errors;
    };
    if non_empty(get(s, "spec_id")).is_none() {
        errors.push("spec_id must be a non-empty string".into());
    }
    if !get(s, "spec_version")
        .and_then(Value::as_f64)
        .is_some_and(|v| VERSIONS.contains(&v))
    {
        errors.push("spec_version must be one of: 1, 2".into());
    }
    if non_empty(get(s, "name")).is_none() {
        errors.push("name must be a non-empty string".into());
    }
    if one_of(get(s, "mode"), &MODES).is_none() {
        errors.push(format!("mode must be one of: {}", MODES.join(", ")));
    }
    if one_of(get(s, "selfEdit"), &["off", "individual"]).is_none() {
        errors.push("selfEdit must be one of: off, individual".into());
    }
    for key in ["created_at", "updated_at"] {
        if !get(s, key).is_some_and(Value::is_number) {
            errors.push(format!("{key} must be a number (epoch ms)"));
        }
    }
    for key in ["description", "persona", "model"] {
        if wrong_string(s, key) {
            errors.push(format!("{key} must be a string when present"));
        }
    }
    let tools = get(s, "tools");
    if !strings(tools) {
        errors.push("tools must be a string[]".into());
    }
    if !strings(get(s, "egress")) {
        errors.push("egress must be a string[]".into());
    }
    if let Some(secrets) = get(s, "secrets") {
        match secrets.as_array() {
            None => errors.push("secrets must be an array when present".into()),
            Some(secrets) => {
                let mut names = HashSet::new();
                for (i, secret) in secrets.iter().enumerate() {
                    if object(secret) {
                        check_secret(i, secret, &mut names, &mut errors);
                    } else {
                        errors.push(format!("secrets[{i}] must be an object"));
                    }
                }
            }
        }
    }

    let nodes = get(s, "nodes").and_then(Value::as_array);
    let mut ids = Vec::new();
    let mut seen = HashSet::new();
    match nodes {
        Some(nodes) if !nodes.is_empty() => {
            for (i, node) in nodes.iter().enumerate() {
                if object(node) {
                    check_node(i, node, tools, &mut ids, &mut seen, &mut errors);
                } else {
                    errors.push(format!("nodes[{i}] must be an object"));
                }
            }
        }
        _ => errors.push("nodes must be a non-empty array".into()),
    }

    let edges = get(s, "edges").and_then(Value::as_array);
    if let Some(edges) = edges {
        let mut edge_ids = HashSet::new();
        for (i, edge) in edges.iter().enumerate() {
            if !object(edge) {
                errors.push(format!("edges[{i}] must be an object"));
                continue;
            }
            match non_empty(get(edge, "id")) {
                None => errors.push(format!("edges[{i}].id must be a non-empty string")),
                Some(id) => {
                    if !edge_ids.insert(id) {
                        errors.push(format!("duplicate edge id: {id}"));
                    }
                }
            }
            for end in ["from", "to"] {
                if !str_at(edge, end).is_some_and(|id| seen.contains(id)) {
                    errors.push(format!("edges[{i}].{end} is not an existing node id"));
                }
            }
            if let Some(from) = str_at(edge, "from")
                && str_at(edge, "to") == Some(from)
            {
                errors.push(format!("edges[{i}] is a self-loop ({from})"));
            }
            if wrong_string(edge, "label") {
                errors.push(format!("edges[{i}].label must be a string when present"));
            }
        }
    } else {
        errors.push("edges must be an array".into());
    }

    if let (Some(nodes), Some(edges)) = (nodes, edges) {
        let mut outs: HashMap<&str, usize> = HashMap::new();
        for from in edges.iter().filter_map(|e| str_at(e, "from")) {
            *outs.entry(from).or_default() += 1;
        }
        for node in nodes {
            if str_at(node, "kind") == Some("branch")
                && let Some(id) = str_at(node, "id")
                && outs.get(id).copied().unwrap_or(0) < 2
            {
                let label = get(node, "label")
                    .filter(|v| !v.is_null())
                    .map_or_else(|| id.to_owned(), js_string);
                errors.push(format!(
                    "branch node \"{label}\" needs at least two outgoing edges"
                ));
            }
        }
    }

    let edges = edges.map_or(&[][..], Vec::as_slice);
    if errors.is_empty() && has_cycle(&ids, edges) {
        errors.push("workflow must be acyclic (v1 is a DAG); a cycle was found".into());
    }
    if errors.is_empty() {
        let entered: HashSet<&str> = edges.iter().filter_map(|e| str_at(e, "to")).collect();
        if ids.iter().all(|id| entered.contains(id)) {
            errors.push("workflow has no entry node (every node has an incoming edge)".into());
        }
    }
    errors
}

/// Whether a spec embeds what looks like a secret value (`assertSecretFree` throws on it). The detectors are the
/// ones the user commands are checked with.
pub(super) fn holds_secret(spec: &Value) -> bool {
    let mut fields: Vec<Option<&Value>> = ["name", "description", "persona"]
        .map(|key| get(spec, key))
        .to_vec();
    for node in list(spec, "nodes") {
        fields.extend([get(node, "label"), get(node, "prompt")]);
    }
    for secret in list(spec, "secrets") {
        let how = get(secret, "provisioning");
        let ticket = how.and_then(|p| get(p, "ticket"));
        fields.extend([
            get(secret, "purpose"),
            how.and_then(|p| get(p, "instructions")),
            ticket.and_then(|t| get(t, "system")),
            ticket.and_then(|t| get(t, "rationale")),
            how.and_then(|p| get(p, "provider"))
                .and_then(|p| get(p, "ref")),
        ]);
        fields
            .extend(entries(ticket.and_then(|t| get(t, "template"))).map(|(_, value)| Some(value)));
    }
    fields
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|text| !secret_leaks(text).is_empty())
}

/// `collectSpecText`: every piece of free text of a valid spec, which the import gate scans.
pub(super) fn free_text(spec: &Value) -> String {
    let mut parts = vec![str_at(spec, "name").unwrap_or_default().to_owned()];
    parts.extend(text_at(spec, "description"));
    parts.extend(text_at(spec, "persona"));
    for secret in list(spec, "secrets") {
        parts.extend(text_at(secret, "purpose"));
        let empty = Value::Object(Map::new());
        let how = get(secret, "provisioning").unwrap_or(&empty);
        let ticket = get(how, "ticket").unwrap_or(&empty);
        parts.extend(text_at(how, "instructions"));
        parts.extend(text_at(ticket, "system"));
        parts.extend(text_at(ticket, "rationale"));
        parts.extend(get(how, "provider").and_then(|p| text_at(p, "ref")));
        parts.extend(entries(get(ticket, "template")).map(|(_, v)| js_string(v)));
    }
    for node in list(spec, "nodes") {
        parts.push(get(node, "label").map_or_else(String::new, js_string));
        parts.extend(text_at(node, "prompt"));
    }
    parts.join("\n")
}
