// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The appended system prompt of each mode, and what a session attached to an engine shares with the
//! desktop chat (`APPENDED_POLICY` of `harness/launcher/lucid_acp.ts`; `MASTER_APPENDED_POLICY`,
//! `cliMasterSession` and `MASTER_ENGINE_ENV` of `desktop/master_extensions.ts`).
//!
//! The policy texts are constants without any byte of one session (no time, folder, session id or agent
//! name), so the provider's prompt cache holds across starts. They are copies of the template literals
//! in `harness/prompt/assembler.ts`: `tests/args.rs` reads that file and fails when a copy differs.

use crate::session_args::{Chat, SessionKind, chat_session};

/// The appended policy of `lucid acp`, `--mode rpc` and a session without an engine: delegation, then
/// build.
pub const APPENDED_POLICY: &str = include_str!("../policy/appended.txt");

/// The appended policy of a session attached to an engine, the desktop chat's. It starts with
/// [`APPENDED_POLICY`] and adds the policies of the tools the engine backs.
pub const MASTER_APPENDED_POLICY: &str = include_str!("../policy/master.txt");

/// The variables an engine sets for its chat's omp: the addresses its extensions call, and the Creator
/// flag. A session attached to an engine gets its own from the engine, so the ones it inherited from
/// the shell it was started in are left out of omp's environment.
pub const MASTER_ENGINE_ENV: [&str; 34] = [
    "LUCID_BROWSER_URL",
    "LUCID_CHECKIN_PEERS_URL",
    "LUCID_CHECKIN_REPLY_URL",
    "LUCID_CHECKIN_SEND_URL",
    "LUCID_CHECKOUT_GATE_URL",
    "LUCID_CHECKOUT_WRITE_URL",
    "LUCID_DESIGN_MANIFEST_URL",
    "LUCID_DESIGN_OPS_URL",
    "LUCID_DESIGN_RESULT_URL",
    "LUCID_DEV_URL",
    "LUCID_DRIFT_CALL_URL",
    "LUCID_DRIFT_LIBRARY_URL",
    "LUCID_DRIFT_STATUS_URL",
    "LUCID_FLEET_STATUS_URL",
    "LUCID_GIT_URL",
    "LUCID_IMG2THREEJS",
    "LUCID_INTERJECT_URL",
    "LUCID_JUDGMENT_URL",
    "LUCID_KB_RETRIEVE_URL",
    "LUCID_KG_RECALL_URL",
    "LUCID_KG_RETAIN_URL",
    "LUCID_OPENFILM_JOB_URL",
    "LUCID_OPENFILM_LOOK_URL",
    "LUCID_OPENFILM_RENDER_URL",
    "LUCID_PREVIEW_ACT_URL",
    "LUCID_PREVIEW_INSPECT_URL",
    "LUCID_PREVIEW_OPEN_URL",
    "LUCID_PREVIEW_SHOT_URL",
    "LUCID_SANDBOX_GRANT_URL",
    "LUCID_STREAM_BEAT_URL",
    "LUCID_TOOL_APPROVAL_URL",
    "LUCID_TOOL_META_URL",
    "LUCID_USAGE_REPORT_URL",
    "LUCID_WEB_READ_URL",
];

/// The chat's extensions a session in a terminal never loads, whatever the engine: folder grants widen
/// the chat's own sandbox, the secret dialog shows only in a desktop chat turn, and the engine stops
/// only its own chat's omp.
pub const NEVER_IN_A_TERMINAL: [&str; 3] = [
    "sandbox_grant_extension",
    "secret_intake_extension",
    "open_work_extension",
];
/// Need the app's window: off on an engine without one.
pub const NEEDS_WINDOW: [&str; 2] = ["browser_extension", "secret_intake_extension"];
/// Need a Creator build.
pub const NEEDS_CREATOR: [&str; 4] = [
    "design_extension",
    "drift_extension",
    "openfilm_extension",
    "img2threejs_extension",
];

/// What the engine a session attached to can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineKind {
    /// It has the app's window.
    pub window: bool,
    /// It is a Creator build.
    pub creator: bool,
    /// It has the code graph.
    pub code_graph: bool,
}

/// Why a session in a terminal does not load one of the chat's extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Omitted {
    /// The engine has no window.
    NoWindow,
    /// The engine is not a Creator build.
    NotCreator,
    /// It works only in the desktop chat.
    ChatOnly,
}

/// The session of a `lucid` attached to an engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MasterSession {
    /// What it loads: the chat's protecting extensions, and the chat's other ones it can use.
    pub session: SessionKind,
    /// The chat's extensions it does not load, each with why.
    pub omitted: Vec<(&'static str, Omitted)>,
}

/// The session of a `lucid` attached to an engine: the desktop chat's, without
/// [`NEVER_IN_A_TERMINAL`] and without what the engine lacks. One list decides both, so they cannot
/// drift apart.
pub fn cli_master_session(engine: EngineKind) -> MasterSession {
    let chat = chat_session(Chat {
        code_graph: engine.code_graph,
    });
    let mut convenience = Vec::new();
    let mut omitted = Vec::new();
    for name in chat.convenience {
        let why = if NEEDS_WINDOW.contains(&name) && !engine.window {
            Some(Omitted::NoWindow)
        } else if NEEDS_CREATOR.contains(&name) && !engine.creator {
            Some(Omitted::NotCreator)
        } else if NEVER_IN_A_TERMINAL.contains(&name) {
            Some(Omitted::ChatOnly)
        } else {
            None
        };
        match why {
            Some(why) => omitted.push((name, why)),
            None => convenience.push(name),
        }
    }
    MasterSession {
        session: SessionKind {
            protects: chat.protects,
            convenience,
        },
        omitted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_args::Protecting;

    // `lucid_acp.test.ts`: "APPENDED_POLICY is byte-identical to acp_backend's DELEGATION+BUILD order".
    #[test]
    fn the_appended_policy_is_delegation_then_build() {
        assert!(APPENDED_POLICY.starts_with("<delegation>\n"));
        assert!(APPENDED_POLICY.ends_with("</build>"));
        assert!(APPENDED_POLICY.contains("</delegation>\n\n<build>\n"));
    }

    #[test]
    fn the_master_policy_starts_with_the_appended_policy() {
        let rest = MASTER_APPENDED_POLICY
            .strip_prefix(APPENDED_POLICY)
            .expect("the same first bytes");
        assert!(rest.starts_with("\n\n<preview>\n"));
        assert!(MASTER_APPENDED_POLICY.ends_with("</jev>"));
        let order: Vec<usize> = [
            "<delegation>",
            "<build>",
            "<preview>",
            "<engagement>",
            "<agent-builder>",
            "<slash-commands>",
            "<data-integration>",
            "<jev>",
        ]
        .iter()
        .map(|tag| MASTER_APPENDED_POLICY.find(tag).expect("every policy"))
        .collect();
        assert!(order.is_sorted());
    }

    #[test]
    fn the_policies_hold_no_carriage_return() {
        assert!(!MASTER_APPENDED_POLICY.contains('\r'));
    }

    // `desktop/master_extensions_parity.test.ts`: "same inputs, same set".
    #[test]
    fn same_inputs_same_set() {
        for bits in 0..8 {
            let engine = EngineKind {
                window: bits & 1 != 0,
                creator: bits & 2 != 0,
                code_graph: bits & 4 != 0,
            };
            let chat = chat_session(Chat {
                code_graph: engine.code_graph,
            });
            let got = cli_master_session(engine);
            assert_eq!(got.session.protects, chat.protects);
            // The chat's order is kept, and every extension of the chat is loaded or omitted with a reason.
            let left: Vec<&str> = got.omitted.iter().map(|(n, _)| *n).collect();
            let kept: Vec<&str> = chat
                .convenience
                .iter()
                .copied()
                .filter(|n| !left.contains(n))
                .collect();
            assert_eq!(got.session.convenience, kept);
            let want: Vec<&str> = chat
                .convenience
                .iter()
                .copied()
                .filter(|n| {
                    NEVER_IN_A_TERMINAL.contains(n)
                        || (!engine.window && *n == "browser_extension")
                        || (!engine.creator && NEEDS_CREATOR.contains(n))
                })
                .collect();
            assert_eq!(left, want, "{engine:?}");
        }
    }

    // "the TUI on a GUI engine gets the browser; secret intake and sandbox grant are omitted".
    #[test]
    fn an_engine_with_a_window_gives_the_browser_and_not_the_chats_own_tools() {
        let got = cli_master_session(EngineKind {
            window: true,
            creator: true,
            code_graph: true,
        });
        assert!(got.session.convenience.contains(&"browser_extension"));
        assert!(got.session.protects.contains(&Protecting::VaultRedact));
        for name in ["secret_intake_extension", "sandbox_grant_extension"] {
            assert!(!got.session.convenience.contains(&name));
            assert!(got.omitted.contains(&(name, Omitted::ChatOnly)), "{name}");
        }
    }

    // "A7 (function level): a headless engine loads no GUI-window extension".
    #[test]
    fn an_engine_without_a_window_loads_nothing_that_needs_one() {
        let got = cli_master_session(EngineKind {
            window: false,
            creator: true,
            code_graph: true,
        });
        for name in ["browser_extension", "secret_intake_extension"] {
            assert!(!got.session.convenience.contains(&name));
            assert!(got.omitted.contains(&(name, Omitted::NoWindow)), "{name}");
        }
    }
}
