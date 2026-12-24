// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The front door (`lucid-engine-rs`, the crate `lucid-engine`): the program that listens on the port the app knows and
//! starts the TypeScript engine behind it. [`put_in_front`] is the one place that decides how it is started.
//!
//! The supervisor treats it as the engine: it answers the health check with the engine's nonce, its stop takes the engine
//! along, and its output holds the engine's. What differs is in here: the tokens go to its standard input and are in no
//! environment, and it starts an engine that has crashed again by itself, which its log tells ([`engine_is_down`]).

use std::fmt;
use std::path::PathBuf;

use serde_json::json;

use super::launch::{EnvPlan, SpawnPlan};
use super::launch_keys::Token;

/// Set to `1` it starts the engine without the front door. The way back for one release.
pub const DIRECT: &str = "LUCID_ENGINE_DIRECT";
/// How it ends when another program has the port (`ENGINE_EXIT_PORT_BUSY`, `desktop/engine_boot.ts`).
pub const EXIT_PORT_BUSY: i32 = 48;

/// Its file name on a `process.platform`.
pub fn exe_name(platform: &str) -> &'static str {
    if platform == "win32" {
        "lucid-engine-rs.exe"
    } else {
        "lucid-engine-rs"
    }
}

/// What a program is told on its standard input, as one line (`docs/parity/engine-start-line.md`). Its `Debug` redacts.
#[derive(Clone, PartialEq, Eq)]
pub struct StartLine(String);

impl StartLine {
    /// The line, its newline included.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for StartLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StartLine(<redacted>)")
    }
}

/// The variables that hold a token for an engine without a start line.
const TOKENS: [&str; 3] = [
    "LUCID_MAIN_TOKEN",
    "LUCID_VAULT_MAIN_TOKEN",
    "LUCID_SETTINGS_TOKEN",
];

/// The start of `door` in front of the engine that `engine` starts, on the public port `port`.
pub fn put_in_front(
    door: PathBuf,
    engine: SpawnPlan,
    port: u16,
    main_token: &Token,
    vault_token: &Token,
) -> SpawnPlan {
    let line = json!({
        "v": 1,
        "mainToken": main_token.expose(),
        "vaultToken": vault_token.expose(),
    });
    let mut args = vec![
        "--port".to_owned(),
        port.to_string(),
        "--engine-folder".to_owned(),
        engine.cwd.display().to_string(),
        "--".to_owned(),
        engine.program.display().to_string(),
    ];
    args.extend(engine.args);
    let mut env = EnvPlan::new(engine.env.keys());
    env.extend(
        engine
            .env
            .vars()
            .iter()
            .filter(|(name, _)| !TOKENS.iter().any(|t| engine.env.keys().same(t, name))),
    );
    env.set("LUCID_ENGINE_HANDOFF", "stdin");
    SpawnPlan {
        program: door,
        args,
        cwd: engine.cwd,
        env,
        compiled: engine.compiled,
        line: Some(StartLine(format!("{line}\n"))),
    }
}

/// What its own lines in the output begin with.
pub const LOG_MARK: &str = "[front-door] ";

/// Why it ended without an engine, from the end of its output.
pub fn refusal(tail: &str) -> Option<&str> {
    let mark = "[front-door] cannot start: ";
    let at = tail.rfind(mark)? + mark.len();
    tail[at..].lines().next()
}

/// What it last had to say to the user, from the end of its output.
pub fn for_the_user(tail: &str) -> Option<&str> {
    let mark = "[front-door] for the user: ";
    let (_, rest) = tail.rsplit_once(mark)?;
    // Without its end the line is still being written.
    rest.split_once('\n').map(|(line, _)| line.trim_end())
}

/// What it waits for before it starts the engine, from the end of its output. `None` once it goes on.
pub fn waiting(tail: &str) -> Option<&str> {
    let last = &tail[tail.rfind(LOG_MARK)? + LOG_MARK.len()..];
    let (line, _) = last.split_once('\n')?;
    line.strip_prefix("waiting: ")
}

/// Whether the engine behind it has ended and the next one is not up yet, from the end of its output. An engine that is
/// down prints nothing, so the line about it stays there.
pub fn engine_is_down(tail: &str) -> bool {
    let mark = "[front-door] the TypeScript engine ";
    tail.rfind(mark)
        .is_some_and(|at| !tail[at + mark.len()..].starts_with("is up"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn the_tokens_are_on_the_line_and_nowhere_else() {
        let (main, vault) = ("MAIN-SECRET".to_owned(), "VAULT-SECRET".to_owned());
        for platform in ["linux", "win32"] {
            let mut env = EnvPlan::new(super::super::launch::EnvKeys::for_platform(platform));
            env.set("PORT", "5319");
            env.set("LUCID_MAIN_TOKEN", main.as_str());
            env.set("LUCID_VAULT_MAIN_TOKEN", vault.as_str());
            // From outside, in letters that Windows takes for the same name.
            env.set("LUCID_SETTINGS_TOKEN", "SETTINGS-SECRET");
            let direct = SpawnPlan {
                program: "/b/bun".into(),
                args: vec!["run".into(), "desktop/dev.ts".into()],
                cwd: "/repo".into(),
                env,
                compiled: false,
                line: None,
            };
            let plan = put_in_front(
                "/app/lucid-engine-rs".into(),
                direct,
                5319,
                &Token::new(main.clone()),
                &Token::new(vault.clone()),
            );
            assert_eq!(plan.program, Path::new("/app/lucid-engine-rs"));
            assert_eq!(
                plan.args,
                [
                    "--port",
                    "5319",
                    "--engine-folder",
                    "/repo",
                    "--",
                    "/b/bun",
                    "run",
                    "desktop/dev.ts"
                ]
            );
            assert_eq!(plan.env.get("PORT"), Some("5319"));
            assert_eq!(plan.env.get("LUCID_ENGINE_HANDOFF"), Some("stdin"));
            let open = format!("{:?}{plan:?}", plan.env.vars());
            assert!(!open.contains("SECRET"), "{open}");
            let line = plan.line.expect("a line");
            assert_eq!(
                line.expose(),
                "{\"v\":1,\"mainToken\":\"MAIN-SECRET\",\"vaultToken\":\"VAULT-SECRET\"}\n"
            );
        }
    }

    #[test]
    fn its_log_tells_of_the_engine() {
        let mark = |lines: &[&str]| {
            let line = |s: &&str| format!("noise[front-door] the TypeScript engine {s}\nmore\n");
            lines.iter().map(line).collect::<String>()
        };
        assert!(!engine_is_down(""));
        assert!(!engine_is_down("the TypeScript engine is down"));
        assert!(engine_is_down(&mark(&["is down: it ended"])));
        assert!(engine_is_down(&mark(&["is up", "is down: x"])));
        assert!(engine_is_down(&mark(&["is down: x", "starts"])));
        assert!(engine_is_down(&mark(&["is up", "starts again, because"])));
        assert!(!engine_is_down(&mark(&["starts", "is up"])));
        assert_eq!(
            refusal("a\n[front-door] cannot start: it ended with 1\nb"),
            Some("it ended with 1")
        );
        assert_eq!(refusal("a\n"), None);
        let told = "[front-door] for the user: a\nx\n[front-door] for the user: b c\r\ny\n";
        assert_eq!(for_the_user(told), Some("b c"));
        assert_eq!(for_the_user("[front-door] for the user: half"), None);
        assert_eq!(for_the_user("for the user: a\n"), None);
        let waits = "a\n[front-door] waiting: another LUCID\nb";
        assert_eq!(waiting(waits), Some("another LUCID"));
        assert_eq!(waiting("[front-door] waiting: anoth"), None, "half a line");
        assert_eq!(waiting(&format!("{waits}{}", mark(&["starts"]))), None);
        assert_eq!(waiting("waiting: a\n"), None);
    }
}
