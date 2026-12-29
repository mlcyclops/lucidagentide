// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Which mode an argv is (port of `main` in `harness/launcher/lucid_acp.ts`). The session, `acp`,
//! `--mode rpc`, `check`, `job`, `stats`, `hub` and the help are run here; `herd`, `kb`, `agent-firewall`
//! and `browser-relay native-host` are passed on to the TypeScript launcher.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use crate::repo::{process_env, repo_root};
use crate::{delegate, environment, preflight, stats};

/// The usage text of `-h`, `--help` and `help`. It goes to stderr and the exit code is 0.
///
/// It is the text of the TypeScript launcher but for the four lines that name the session in a terminal: the
/// usage line, `(default)`, `session` and `Fail-closed`.
pub const HELP: &str = concat!(
    "usage: lucid [omp args\u{2026}] | lucid acp [--isolate] | lucid session [omp args\u{2026}] | lucid herd [args\u{2026}] | lucid kb [list|pages|show|search] | lucid stats [--json] | lucid check | lucid agent-firewall --conn <id>\n",
    "  (default)       Bare `lucid` starts the gated session in a terminal \u{2014} same as `lucid session`. Non-subcommand args pass through to omp (initial prompt, --model, -p, \u{2026}).\n",
    "  acp             Start the gated Lucid ACP agent (omp + the in-process security gate) for an IDE client.\n",
    "  session         Start the gated Lucid agent in omp's native terminal UI (explicit spelling of the default).\n",
    "                  Attaches to the LUCID engine (starting a headless one if none runs) for its engine-backed tools;\n",
    "                  `--no-engine` or LUCID_TUI_ENGINE=0 starts without the engine.\n",
    "                  Unattended by default: a website not on the allowed list is refused at once, never asked about;\n",
    "                  `--attended` or LUCID_ATTENDED=1 asks instead. Allow a site: add it to allowHosts in ~/.omp/lucid-egress.json.\n",
    "  job wake        Wake an ARMED scheduled job (what an OS task or cloud agent runs): `lucid job wake <jobId> [--trigger <name>]`.\n",
    "  herd            Herd, the optional free add-on: a hub server that outlives the terminal (Q detaches, `lucid herd` reattaches). Install it in the IDE: Plugins, Free, Herd.\n",
    "  stats           Print session spend + KV-cache + context metrics (--json for editors; --budgets adds rate limits).\n",
    "  kb              Browse the knowledge graph(s): list | pages | show <id|slug> | search <query> (--json for editors, --kg <id> to target a KG).\n",
    "  check           Run the fail-closed preflight (gate + scanner) and exit 0 (ready) / 1 (unavailable).\n",
    "  agent-firewall  Serve the stdio MCP firewall proxy to a remote ACP agent (hermes/openclaw) \u{2014} ADR-0147.\n",
    "  Fail-closed: `lucid` in a terminal and `acp` refuse to start if the gate or scanner sidecar is unavailable.\n",
);

/// Why nothing is started with `home` as the home folder: one that is not absolute, an empty one too, would
/// be looked up in the folder the user is in.
pub(crate) fn home_refusal(home: &str) -> Option<String> {
    (!Path::new(home).is_absolute())
        .then(|| format!("the home folder ({home}) must be an absolute path"))
}

/// What `lucid hub` prints on stderr before it exits 2.
pub const HUB_REMOVED: &str =
    "lucid: the terminal hub was removed (ADR-0803); use the desktop app or lucid herd.\n";

/// What `lucid agent-firewall` without a connection id prints on stderr before it exits 2.
pub const AGENT_FIREWALL_USAGE: &str = "usage: lucid agent-firewall --conn <id>\n";

/// A mode the TypeScript launcher still runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Delegated {
    /// `lucid herd [args]`.
    Herd,
    /// `lucid kb ..`.
    Kb,
    /// `lucid agent-firewall --conn <id>`.
    AgentFirewall,
    /// `lucid browser-relay native-host`.
    RelayHost,
}

/// What an argv asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mode {
    /// `-h`, `--help`, `help`.
    Help,
    /// `hub`: removed, refused.
    Hub,
    /// `stats [--json] [--budgets] [--session <id>]`.
    Stats,
    /// `agent-firewall` without `--conn <id>`.
    AgentFirewallUsage,
    /// The gated session in a terminal: `lucid [omp args]` with the whole argv passed through to omp, or
    /// `lucid session [omp args]`.
    Session,
    /// `lucid acp [--isolate]`.
    Acp,
    /// `lucid --mode rpc [..]`.
    Rpc,
    /// `lucid check`.
    Check,
    /// `lucid job ..`.
    Job,
    /// Run by the TypeScript launcher.
    Delegate(Delegated),
}

/// The mode of `argv` (the arguments after the program name), in the order the TypeScript checks them.
pub fn mode<S: AsRef<str>>(argv: &[S]) -> Mode {
    let arg = |i: usize| argv.get(i).map(AsRef::as_ref);
    let Some(sub) = arg(0) else {
        return Mode::Session;
    };
    let delegated = match sub {
        "check" => return Mode::Check,
        "agent-firewall" => {
            // The argument after the first `--conn`, and it must not be empty.
            let conn = argv
                .iter()
                .skip(1)
                .position(|a| a.as_ref() == "--conn")
                .and_then(|i| arg(i + 2));
            if conn.is_none_or(str::is_empty) {
                return Mode::AgentFirewallUsage;
            }
            Delegated::AgentFirewall
        }
        "stats" => return Mode::Stats,
        "kb" => Delegated::Kb,
        "hub" => return Mode::Hub,
        "job" => return Mode::Job,
        "herd" => Delegated::Herd,
        // The second is the launcher's older word for it, still accepted.
        "session" | OLD_SESSION => return Mode::Session,
        "acp" => return Mode::Acp,
        "browser-relay" if arg(1) == Some("native-host") => Delegated::RelayHost,
        "--mode" if arg(1) == Some("rpc") => return Mode::Rpc,
        "-h" | "--help" | "help" => return Mode::Help,
        _ => return Mode::Session,
    };
    Mode::Delegate(delegated)
}

/// The word the TypeScript launcher knows the explicit session by.
pub(crate) const OLD_SESSION: &str = "tui";

/// Run `lucid` with `argv` (the arguments after the program name) and return its exit code.
///
/// A line that cannot be written (a closed pipe) does not change the exit code, as in the TypeScript.
pub fn run(argv: &[OsString], out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let text: Vec<_> = argv.iter().map(|a| a.to_string_lossy()).collect();
    let asked = mode(&text);
    // Before anything a start does: an environment that two readers can take differently starts nothing.
    if matches!(
        asked,
        Mode::Session | Mode::Acp | Mode::Rpc | Mode::Check | Mode::Job | Mode::Delegate(_)
    ) && let Some(why) = environment::refusal()
    {
        return match asked {
            Mode::Check => say(out, &preflight::check_answer(&Err(why)).0, 1),
            _ => say(err, &format!("lucid: {why}.\n"), 1),
        };
    }
    match asked {
        Mode::Help => say(err, HELP, 0),
        Mode::Hub => say(err, HUB_REMOVED, 2),
        Mode::AgentFirewallUsage => say(err, AGENT_FIREWALL_USAGE, 2),
        Mode::Stats => {
            let cwd = std::env::current_dir().unwrap_or_default();
            let printed = stats::render(
                &text[1..],
                std::env::home_dir().as_deref(),
                &cwd.to_string_lossy(),
            );
            say(out, &printed, 0)
        }
        Mode::Session | Mode::Acp | Mode::Rpc => start(&text, argv, err),
        Mode::Check | Mode::Job => {
            let home = std::env::home_dir().unwrap_or_default();
            let home = home.to_string_lossy();
            let mut env = process_env();
            let repo = match home_refusal(&home) {
                Some(why) => Err(why),
                None => repo_root(),
            };
            match (repo, asked) {
                // Without LUCID's files nothing is ready, and no engine of them can be started.
                (Err(why), Mode::Check) => say(out, &preflight::check_answer(&Err(why)).0, 1),
                (Err(why), _) => say(err, &format!("lucid: {why}.\n"), 1),
                (Ok(repo), Mode::Check) => preflight::check(&mut env, repo, &home, out),
                (Ok(repo), _) => crate::job::run_here(&text[1..], &env, &home, repo, out, err),
            }
        }
        Mode::Delegate(_) => delegate::run(argv, err),
    }
}

/// The session, `acp` or `--mode rpc` of `text`, which is `argv` as text.
#[cfg(unix)]
fn start<S: AsRef<str>>(text: &[S], _argv: &[OsString], err: &mut dyn Write) -> i32 {
    let words: Vec<String> = text.iter().map(|a| a.as_ref().to_owned()).collect();
    crate::run::start_here(&words, err)
}

/// Windows keeps the TypeScript launcher for the runs that start omp (ADR-R012 point 1).
#[cfg(not(unix))]
fn start<S: AsRef<str>>(text: &[S], argv: &[OsString], err: &mut dyn Write) -> i32 {
    // The TypeScript launcher takes `session` for a prompt: it gets its own word.
    if text.first().is_some_and(|a| a.as_ref() == "session") {
        let mut argv = argv.to_vec();
        argv[0] = OsString::from(OLD_SESSION);
        return delegate::run(&argv, err);
    }
    delegate::run(argv, err)
}

fn say(to: &mut dyn Write, text: &str, code: i32) -> i32 {
    // A reader that went away is not an error of this program.
    let _ = to.write_all(text.as_bytes()).and_then(|()| to.flush());
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: fn(Delegated) -> Mode = Mode::Delegate;

    #[test]
    fn help_is_the_text_of_the_typescript_launcher_but_for_the_name_of_the_session() {
        let theirs = include_str!("../../../fixtures/lucid-cli/help.txt");
        let differing: Vec<(usize, &str)> = HELP
            .lines()
            .zip(theirs.lines())
            .enumerate()
            .filter(|(_, (ours, theirs))| ours != theirs)
            .map(|(i, (ours, _))| (i, ours))
            .collect();
        assert_eq!(HELP.lines().count(), theirs.lines().count());
        assert_eq!(
            differing,
            [
                (
                    0,
                    "usage: lucid [omp args\u{2026}] | lucid acp [--isolate] | lucid session [omp args\u{2026}] | lucid herd [args\u{2026}] | lucid kb [list|pages|show|search] | lucid stats [--json] | lucid check | lucid agent-firewall --conn <id>"
                ),
                (
                    1,
                    "  (default)       Bare `lucid` starts the gated session in a terminal \u{2014} same as `lucid session`. Non-subcommand args pass through to omp (initial prompt, --model, -p, \u{2026})."
                ),
                (
                    3,
                    "  session         Start the gated Lucid agent in omp's native terminal UI (explicit spelling of the default)."
                ),
                (
                    14,
                    "  Fail-closed: `lucid` in a terminal and `acp` refuse to start if the gate or scanner sidecar is unavailable."
                ),
            ],
            "regenerate the other lines with native/fixtures/lucid-cli/export.ts"
        );
        // The only place the older word is left is the name of a variable the launcher reads.
        assert_eq!(
            HELP.to_lowercase().matches(OLD_SESSION).count(),
            1,
            "{HELP}"
        );
        assert!(HELP.contains("LUCID_TUI_ENGINE=0"), "{HELP}");
    }

    #[test]
    fn help_flags_print_usage_and_exit_0_without_starting_anything() {
        for flag in ["-h", "--help", "help"] {
            assert_eq!(mode(&[flag]), Mode::Help);
            let (mut out, mut err) = (Vec::new(), Vec::new());
            assert_eq!(run(&[OsString::from(flag)], &mut out, &mut err), 0);
            assert!(out.is_empty(), "the usage goes to stderr");
            assert_eq!(err, HELP.as_bytes());
        }
    }

    #[test]
    fn bare_lucid_and_non_subcommand_args_default_to_the_gated_session() {
        assert_eq!(mode::<&str>(&[]), Mode::Session);
        assert_eq!(mode(&["--model", "haiku", "-p", "hi"]), Mode::Session);
        assert_eq!(mode(&["explain src/auth.ts"]), Mode::Session);
        assert_eq!(mode(&["session", "--continue"]), Mode::Session);
        assert_eq!(mode(&[OLD_SESSION, "--continue"]), Mode::Session);
        // There is no `rpc` subcommand, and help is only the first argument.
        assert_eq!(mode(&["rpc"]), Mode::Session);
        assert_eq!(mode(&["-p", "--help"]), Mode::Session);
    }

    #[test]
    fn acp_routes_to_the_acp_runner_never_the_session_in_a_terminal() {
        assert_eq!(mode(&["acp"]), Mode::Acp);
        assert_eq!(mode(&["acp", "--isolate"]), Mode::Acp);
    }

    #[test]
    fn relay_host_and_rpc_route_to_their_own_runners() {
        assert_eq!(
            mode(&["browser-relay", "native-host"]),
            D(Delegated::RelayHost)
        );
        assert_eq!(mode(&["--mode", "rpc", "--resume", "s1"]), Mode::Rpc);
        // Other modes stay arguments passed through to omp.
        assert_eq!(mode(&["--mode", "json", "-p", "hi"]), Mode::Session);
        assert_eq!(mode(&["browser-relay", "install"]), Mode::Session);
        assert_eq!(mode(&["browser-relay"]), Mode::Session);
        assert_eq!(mode(&["--mode"]), Mode::Session);
    }

    #[test]
    fn the_other_subcommands_route_to_their_handlers() {
        assert_eq!(mode(&["check"]), Mode::Check);
        assert_eq!(mode(&["kb", "list", "--json"]), D(Delegated::Kb));
        assert_eq!(mode(&["job", "wake", "j1"]), Mode::Job);
        assert_eq!(mode(&["herd"]), D(Delegated::Herd));
        assert_eq!(mode(&["stats", "--json"]), Mode::Stats);
    }

    #[test]
    fn hub_says_the_terminal_hub_was_removed_and_exits_2() {
        assert_eq!(mode(&["hub", "status"]), Mode::Hub);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let argv = [OsString::from("hub"), OsString::from("status")];
        assert_eq!(run(&argv, &mut out, &mut err), 2);
        assert!(out.is_empty(), "nothing on stdout");
        assert_eq!(
            String::from_utf8_lossy(&err),
            "lucid: the terminal hub was removed (ADR-0803); use the desktop app or lucid herd.\n"
        );
    }

    #[test]
    fn agent_firewall_needs_a_connection_id() {
        for argv in [
            &["agent-firewall"][..],
            &["agent-firewall", "--conn"],
            &["agent-firewall", "--conn", ""],
            &["agent-firewall", "c1"],
        ] {
            assert_eq!(mode(argv), Mode::AgentFirewallUsage, "{argv:?}");
        }
        assert_eq!(
            mode(&["agent-firewall", "--conn", "c1"]),
            D(Delegated::AgentFirewall)
        );
        assert_eq!(
            mode(&["agent-firewall", "-v", "--conn", "c1"]),
            D(Delegated::AgentFirewall)
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        assert_eq!(
            run(&[OsString::from("agent-firewall")], &mut out, &mut err),
            2
        );
        assert_eq!(
            String::from_utf8_lossy(&err),
            "usage: lucid agent-firewall --conn <id>\n"
        );
    }
}
