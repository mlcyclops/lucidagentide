// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which extensions and settings files an omp session of LUCID has (`sessionArgs` and the session kinds
//! of `harness/launcher/omp_start.ts`).
//!
//! omp gets the protecting files one by one as `--trusted-extension`, so exactly these load and one that
//! does not load ends the session. The order is fixed: the security gate first, the redaction of secrets
//! after every extension that can write into a tool result, the start check last. The other extensions
//! go in by name, and `session_config.yml` is the last settings file, so no other file wins over it.

use std::fmt;

use lucid_base::repo_root::join_path;

use crate::refusal::{Why, protection_refusal};

/// A protecting extension a kind of session has beside the security gate, which every session has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Protecting {
    /// The check of what MCP servers send.
    McpResultGate,
    /// The check-in with other agents.
    Checkin,
    /// The commit check.
    CommitGate,
    /// A built agent's tool list.
    AgentTools,
    /// The redaction of secrets.
    VaultRedact,
}

impl Protecting {
    /// The extension's file name without `.ts`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::McpResultGate => "mcp_result_gate",
            Self::Checkin => "checkin_extension",
            Self::CommitGate => "commit_gate_extension",
            Self::AgentTools => "agent_tools_extension",
            Self::VaultRedact => "vault_redact_extension",
        }
    }
}

/// The order the protecting extensions register in after the security gate and before the others.
const BEFORE: [Protecting; 4] = [
    Protecting::McpResultGate,
    Protecting::Checkin,
    Protecting::CommitGate,
    Protecting::AgentTools,
];

/// omp's option that carries a built agent's tool list.
const AGENT_TOOLS_FLAG: &str = "lucid-agent-tools";

/// What a kind of session loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionKind {
    /// Its protecting extensions beside the security gate.
    pub protects: Vec<Protecting>,
    /// The other extensions by name, in the order they register.
    pub convenience: Vec<&'static str>,
}

/// One session start.
#[derive(Debug, Clone, Copy)]
pub struct SessionStart<'a> {
    /// The folder that holds `harness/omp`.
    pub repo: &'a str,
    /// The protecting extensions beside the security gate.
    pub protects: &'a [Protecting],
    /// The other extensions by name, in the order they register.
    pub convenience: &'a [&'a str],
    /// A built agent's tool list, read when [`Protecting::AgentTools`] is among `protects`.
    pub agent_tools: Option<&'a [&'a str]>,
    /// Settings files in order; `session_config.yml` follows them.
    pub configs: &'a [String],
}

/// Why a session is not started, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRefusal {
    text: String,
    exit_code: u8,
}

impl SessionRefusal {
    pub(crate) fn new(text: String) -> Self {
        Self { text, exit_code: 1 }
    }

    /// A refusal of the arguments the user typed.
    pub(crate) fn usage(text: &str) -> Self {
        Self {
            text: text.to_owned(),
            exit_code: 2,
        }
    }

    /// The exit code of `lucid`: 2 for arguments it does not take, 1 for a session that cannot start.
    pub const fn exit_code(&self) -> u8 {
        self.exit_code
    }
}

impl fmt::Display for SessionRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for SessionRefusal {}

/// Whether a file is on disk: the `exists` of a real start.
pub fn on_disk(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

/// The omp arguments for a session's extensions and settings.
///
/// # Errors
/// [`SessionRefusal`] when a file the session needs is not there by `exists`, or when a built agent has
/// no tool list or one with a name omp cannot have. No session is started then.
pub fn session_args(
    s: &SessionStart<'_>,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, SessionRefusal> {
    let has = |p: Protecting| s.protects.contains(&p);
    let mut names = vec!["security_extension"];
    names.extend(BEFORE.iter().filter(|p| has(**p)).map(|p| p.name()));
    names.push("convenience_extensions");
    if has(Protecting::VaultRedact) {
        names.push(Protecting::VaultRedact.name());
    }
    names.push("session_guard_extension");

    let mut files: Vec<String> = names.iter().map(|n| format!("{n}.ts")).collect();
    files.push("session_config.yml".to_owned());
    let path = |file: &str| join_path(&[s.repo, "harness", "omp", file]);
    let absent: Vec<&str> = files
        .iter()
        .filter(|f| !exists(&path(f)))
        .map(String::as_str)
        .collect();
    if !absent.is_empty() {
        return Err(SessionRefusal::new(protection_refusal(
            &absent,
            Why::Absent,
        )));
    }

    let tools = if has(Protecting::AgentTools) {
        match s.agent_tools {
            Some(t) if t.iter().all(|n| !n.is_empty() && !n.contains(',')) => Some(t),
            _ => return Err(SessionRefusal::new(
                "LUCID did not start this agent: its tool list is missing or has a name omp cannot have. Open the agent in the Agent Builder and save it again.".to_owned(),
            )),
        }
    } else {
        None
    };

    let settings = files.pop().unwrap_or_default();
    let mut args = Vec::new();
    for file in &files {
        args.extend(["--trusted-extension".to_owned(), path(file)]);
    }
    if let Some(tools) = tools {
        args.push(format!("--{AGENT_TOOLS_FLAG}={}", tools.join(",")));
    }
    if !s.convenience.is_empty() {
        args.extend(["--lucid-extensions".to_owned(), s.convenience.join(",")]);
    }
    for config in s.configs.iter().cloned().chain([path(&settings)]) {
        args.extend(["--config".to_owned(), config]);
    }
    Ok(args)
}

const ALL: [Protecting; 4] = [
    Protecting::McpResultGate,
    Protecting::Checkin,
    Protecting::CommitGate,
    Protecting::VaultRedact,
];
/// The `AskSage` and Azure sign-ins: each does nothing until its own settings ask for it.
const PROVIDERS: [&str; 2] = ["asksage_extension", "azure_entra_extension"];
/// What a session reports to its engine. After every extension that registers a tool.
const LANE_REPORTS: [&str; 2] = ["stream_beat_extension", "usage_capture_extension"];

/// What a desktop chat has beside its fixed parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chat {
    /// The code graph tools.
    pub code_graph: bool,
}

/// The desktop chat. Only it has the tools that need the app's window or a single owner.
pub fn chat_session(chat: Chat) -> SessionKind {
    let mut convenience = PROVIDERS.to_vec();
    convenience.push("preview_extension");
    if chat.code_graph {
        convenience.push("codegraph_extension");
    }
    convenience.extend([
        "knowledge_extension",
        "artifact_tools_extension",
        "agent_builder_extension",
        "slash_command_extension",
        "fleet_extension",
        "sandbox_grant_extension",
        "interject_extension",
        "browser_extension",
        "secret_intake_extension",
        "design_extension",
        "drift_extension",
        "openfilm_extension",
        "img2threejs_extension",
        "tool_meta_extension",
        "judgment_extension",
    ]);
    convenience.extend(LANE_REPORTS);
    convenience.push("open_work_extension");
    SessionKind {
        protects: ALL.to_vec(),
        convenience,
    }
}

/// A fleet lane, and a scheduled job, which runs in one.
pub fn lane_session() -> SessionKind {
    let mut convenience = PROVIDERS.to_vec();
    convenience.extend(["artifact_tools_extension", "interject_extension"]);
    convenience.extend(LANE_REPORTS);
    SessionKind {
        protects: ALL.to_vec(),
        convenience,
    }
}

/// A side completion: text only, on its own omp.
pub fn side_session() -> SessionKind {
    SessionKind {
        protects: vec![Protecting::VaultRedact],
        convenience: PROVIDERS.to_vec(),
    }
}

/// `lucid acp`, the session in a terminal without an engine, and the browser panel's session.
pub fn terminal_session() -> SessionKind {
    SessionKind {
        protects: vec![Protecting::McpResultGate],
        convenience: PROVIDERS.to_vec(),
    }
}

/// One run of a built agent, with nobody to answer a question.
pub fn agent_session() -> SessionKind {
    SessionKind {
        protects: vec![
            Protecting::AgentTools,
            Protecting::McpResultGate,
            Protecting::VaultRedact,
        ],
        convenience: vec!["azure_entra_extension"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "/opt/lucid";

    fn start<'a>(kind: &'a SessionKind, configs: &'a [String]) -> SessionStart<'a> {
        SessionStart {
            repo: REPO,
            protects: &kind.protects,
            convenience: &kind.convenience,
            agent_tools: None,
            configs,
        }
    }

    /// The extension names after each `--trusted-extension`.
    fn trusted_names(args: &[String]) -> Vec<String> {
        args.windows(2)
            .filter(|w| w[0] == "--trusted-extension")
            .map(|w| {
                let file = w[1].rsplit(['/', '\\']).next().unwrap_or_default();
                file.trim_end_matches(".ts").to_owned()
            })
            .collect()
    }

    // `omp_start.test.ts`: "every kind of session: gate first, redaction after the convenience extensions,
    // guard last, session settings last".
    #[test]
    fn every_kind_gate_first_redaction_after_the_loader_guard_last_session_settings_last() {
        let configs = ["/a.yml".to_owned()];
        for kind in [
            chat_session(Chat { code_graph: true }),
            lane_session(),
            side_session(),
            terminal_session(),
        ] {
            let args = session_args(&start(&kind, &configs), &|_| true).expect("starts");
            let names = trusted_names(&args);
            assert_eq!(
                names.first().map(String::as_str),
                Some("security_extension")
            );
            assert_eq!(
                names.last().map(String::as_str),
                Some("session_guard_extension")
            );
            let at = |n: &str| names.iter().position(|x| x == n);
            if let Some(redact) = at("vault_redact_extension") {
                assert!(redact > at("convenience_extensions").expect("the loader"));
            }
            assert_eq!(
                args[args.len() - 4..],
                [
                    "--config".to_owned(),
                    "/a.yml".to_owned(),
                    "--config".to_owned(),
                    join_path(&[REPO, "harness", "omp", "session_config.yml"]),
                ]
            );
        }
    }

    #[test]
    fn the_whole_argument_list_of_a_terminal_session() {
        let kind = terminal_session();
        let args = session_args(&start(&kind, &[]), &|_| true).expect("starts");
        let omp = |f: &str| join_path(&[REPO, "harness", "omp", f]);
        assert_eq!(
            args,
            [
                "--trusted-extension".to_owned(),
                omp("security_extension.ts"),
                "--trusted-extension".to_owned(),
                omp("mcp_result_gate.ts"),
                "--trusted-extension".to_owned(),
                omp("convenience_extensions.ts"),
                "--trusted-extension".to_owned(),
                omp("session_guard_extension.ts"),
                "--lucid-extensions".to_owned(),
                "asksage_extension,azure_entra_extension".to_owned(),
                "--config".to_owned(),
                omp("session_config.yml"),
            ]
        );
    }

    // "a built agent's tool list is an argument; without one, or with a name that cannot be told apart, it
    // is not started".
    #[test]
    fn a_built_agents_tool_list_is_an_argument() {
        let kind = agent_session();
        let with = |tools: Option<&[&str]>| {
            session_args(
                &SessionStart {
                    agent_tools: tools,
                    ..start(&kind, &[])
                },
                &|_| true,
            )
        };
        let args = with(Some(&["write", "task"])).expect("starts");
        assert!(args.contains(&"--lucid-agent-tools=write,task".to_owned()));
        // The order of the protecting files does not follow the kind's own list.
        assert_eq!(
            trusted_names(&args),
            [
                "security_extension",
                "mcp_result_gate",
                "agent_tools_extension",
                "convenience_extensions",
                "vault_redact_extension",
                "session_guard_extension"
            ]
        );
        assert!(
            with(Some(&[]))
                .expect("starts")
                .contains(&"--lucid-agent-tools=".to_owned())
        );
        for bad in [None, Some(&["a,b"][..]), Some(&[""][..])] {
            let refusal = with(bad).expect_err("no start").to_string();
            assert!(
                refusal.starts_with("LUCID did not start this agent"),
                "{refusal}"
            );
        }
        // A kind without the tool list extension does not read one.
        let terminal = terminal_session();
        let args = session_args(
            &SessionStart {
                agent_tools: Some(&["write"]),
                ..start(&terminal, &[])
            },
            &|_| true,
        )
        .expect("starts");
        assert!(!args.iter().any(|a| a.starts_with("--lucid-agent-tools")));
    }

    // "a missing protecting file is a refusal that names it and says how to repair".
    #[test]
    fn a_missing_protecting_file_is_a_refusal_that_names_it() {
        let kind = lane_session();
        for gone in [
            "security_extension.ts",
            "commit_gate_extension.ts",
            "session_guard_extension.ts",
            "session_config.yml",
        ] {
            let refusal = session_args(&start(&kind, &[]), &|p| !p.ends_with(gone))
                .expect_err("no start")
                .to_string();
            assert!(
                refusal.contains(gone.trim_end_matches(".ts")),
                "{gone}: {refusal}"
            );
            assert!(refusal.ends_with(crate::refusal::REPAIR), "{refusal}");
        }
        let nothing = session_args(&start(&terminal_session(), &[]), &|_| false)
            .expect_err("no start")
            .to_string();
        assert_eq!(
            nothing,
            "LUCID did not start this session: parts that protect it did not load: the security gate (security_extension), the check of what MCP servers send (mcp_result_gate), the loader of LUCID's tools (convenience_extensions), the start check (session_guard_extension), LUCID's omp settings (session_config.yml). Reinstall LUCID to repair it: your settings and sessions stay."
        );
    }
}
