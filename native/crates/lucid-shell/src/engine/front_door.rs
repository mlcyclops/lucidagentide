// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The front door (`lucid-engine-rs`, the crate `lucid-engine`): the program that listens on the port the app knows and
//! starts the TypeScript engine behind it. [`put_in_front`] is the one place that decides how it is started.
//!
//! The supervisor treats it as the engine: it answers the health check with the engine's nonce, its stop takes the engine
//! along, and its output holds the engine's. What differs is in here: the tokens go to its standard input and are in no
//! environment, and it starts an engine that has crashed again by itself, which its log tells ([`DoorSays`]).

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

/// The longest line that is looked at. Its own lines about itself are far shorter.
const LINE_MAX: usize = 8192;

/// What the front door said last about itself, taken from its own stream (its stderr, which holds nothing of the
/// engine's) as it arrives. Only a whole line that begins with its mark counts, and each answer is kept by itself: no
/// number and no length of other lines moves one out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoorSays {
    engine: Option<String>,
    refusal: Option<String>,
    waiting: Option<String>,
    /// Its last message for the user, and how many it had.
    for_user: Option<(u32, String)>,
    /// The line that has not ended yet.
    part: String,
    /// That line is longer than [`LINE_MAX`]: what is left of it is no line of its own.
    long: bool,
}

impl DoorSays {
    /// Takes the next piece of its stream.
    pub fn hear(&mut self, mut text: &str) {
        while let Some((line, rest)) = text.split_once('\n') {
            if !self.long && self.part.len() + line.len() <= LINE_MAX {
                self.part.push_str(line);
                self.line();
            }
            self.part.clear();
            self.long = false;
            text = rest;
        }
        if self.long || self.part.len() + text.len() > LINE_MAX {
            self.part.clear();
            self.long = true;
        } else {
            self.part.push_str(text);
        }
    }

    fn line(&mut self) {
        let Some(said) = self.part.trim_end_matches('\r').strip_prefix(LOG_MARK) else {
            return;
        };
        self.waiting = said.strip_prefix("waiting: ").map(str::to_owned);
        if let Some(engine) = said.strip_prefix("the TypeScript engine ") {
            self.engine = Some(engine.to_owned());
        }
        if let Some(why) = said.strip_prefix("cannot start: ") {
            self.refusal = Some(why.to_owned());
        }
        if let Some(text) = said.strip_prefix("for the user: ") {
            let before = self.for_user.as_ref().map_or(0, |(n, _)| *n);
            self.for_user = Some((before.wrapping_add(1), text.to_owned()));
        }
    }

    /// What it last had to say to the user, and which of its messages that is, counted from 1: the same words said
    /// again are a new message.
    pub fn for_the_user(&self) -> Option<(u32, &str)> {
        (self.for_user.as_ref()).map(|(n, text)| (*n, text.as_str()))
    }

    /// Why it ended without an engine.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// What it waits for before it starts the engine. `None` once it goes on, which its next line tells.
    pub fn waiting(&self) -> Option<&str> {
        self.waiting.as_deref()
    }

    /// Whether the engine behind it has ended and the next one is not up yet. An engine that is down prints nothing,
    /// and what the front door prints about others does not count, so its word about the engine stays.
    pub fn engine_is_down(&self) -> bool {
        (self.engine.as_deref()).is_some_and(|says| !says.starts_with("is up"))
    }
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

    fn heard(text: &str) -> DoorSays {
        let mut says = DoorSays::default();
        says.hear(text);
        says
    }

    #[test]
    fn its_log_tells_of_the_engine() {
        let mark = |lines: &[&str]| {
            let line = |s: &&str| format!("[front-door] the TypeScript engine {s}\nmore\n");
            lines.iter().map(line).collect::<String>()
        };
        let down = |text: &str| heard(text).engine_is_down();
        assert!(!down(""));
        assert!(!down("the TypeScript engine is down\n"));
        assert!(down(&mark(&["is down: it ended"])));
        assert!(down(&mark(&["is up", "is down: x"])));
        assert!(down(&mark(&["is down: x", "starts"])));
        assert!(down(&mark(&["is up", "starts again, because"])));
        assert!(!down(&mark(&["starts", "is up"])));
        // Inside a line it is somebody's text, and half a line is not said yet.
        let inside = "[front-door] POST /a[front-door] the TypeScript engine z: refused\n";
        assert!(!down(&format!("{}{inside}", mark(&["is up"]))));
        let half = "[front-door] the TypeScript engine is down";
        assert!(!down(&format!("{}{half}", mark(&["is up"]))));
        let refused = heard("a\n[front-door] cannot start: it ended with 1\nb");
        assert_eq!(refused.refusal(), Some("it ended with 1"));
        assert_eq!(heard("a\n").refusal(), None);
        let waits = "a\n[front-door] waiting: another LUCID\nb\n";
        assert_eq!(heard(waits).waiting(), Some("another LUCID"));
        let half = heard("[front-door] waiting: anoth");
        assert_eq!(half.waiting(), None, "half a line");
        let on = format!("{waits}{}", mark(&["starts"]));
        assert_eq!(heard(&on).waiting(), None);
        assert_eq!(heard("waiting: a\n").waiting(), None);
        let told = "[front-door] for the user: a\nx\n[front-door] for the user: b c\r\ny\n";
        assert_eq!(heard(told).for_the_user(), Some((2, "b c")));
        assert_eq!(
            heard("[front-door] for the user: half").for_the_user(),
            None
        );
        assert_eq!(heard("for the user: a\n").for_the_user(), None);
    }

    /// What it says about the engine is not moved out by its other lines, however many and however long, and comes in
    /// pieces as a pipe gives them.
    #[test]
    fn its_word_about_the_engine_stays_under_any_other_lines() {
        let mut says = heard("[front-door] the TypeScript engine is down: it ended\n");
        for _ in 0..40 {
            says.hear(&format!(
                "[front-door] POST /{}: too large\n",
                "p".repeat(190)
            ));
        }
        assert!(says.engine_is_down(), "many lines");
        // One line of 20000 characters in pieces of 8192, as `pump` reads them: the piece that begins inside it holds
        // the front door's words and is no line.
        let long = format!(
            "[front-door] {}[front-door] the TypeScript engine is up {} /x: too large\n",
            "A".repeat(8192 - 13),
            "A".repeat(11000)
        );
        let (first, rest) = long.split_at(8192);
        assert!(rest.starts_with("[front-door] the TypeScript engine is up"));
        says.hear(first);
        let (second, third) = rest.split_at(8192);
        says.hear(second);
        says.hear(third);
        assert!(says.engine_is_down(), "a long line");
        says.hear("[front-door] the TypeScript eng");
        assert!(says.engine_is_down(), "half a line");
        says.hear("ine is up\r\n[front-door] cannot start: x\n");
        assert!(!says.engine_is_down());
        assert_eq!(says.refusal(), Some("x"));
        // The engine cannot choose the words of the start screen: its lines are not in this stream, and in any other
        // place of a line they are not the front door's.
        says.hear("x [front-door] waiting: for you\n x[front-door] cannot start: y\n");
        assert_eq!((says.waiting(), says.refusal()), (None, Some("x")));
    }
}
