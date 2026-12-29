// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The omp arguments of each mode, and what `lucid` takes out of the user's arguments before omp sees
//! them (`buildAcpArgs`, `buildRpcArgs`, `buildTuiArgs` and `tuiAttended` of
//! `harness/launcher/lucid_acp.ts`; `takeLauncherFlag` and `tuiEngineWanted` of
//! `harness/launcher/tui_attach.ts`).
//!
//! Every mode starts with the extensions and settings of [`session_args`], the security gate first, and
//! then the appended policy. The user's own arguments come last. `lucid`'s own flags and the refusal of
//! an extension option only look before a `--`: what follows it reaches omp as it was typed.

use crate::policy::{APPENDED_POLICY, MASTER_APPENDED_POLICY};
use crate::repo::{Env, assets};
use crate::session_args::{
    SessionKind, SessionRefusal, SessionStart, session_args, terminal_session,
};

/// The variable that tells the web gate inside omp nobody is there to answer: `1`, or `0` when the
/// session is attended.
pub const UNATTENDED_ENV: &str = "LUCID_WEB_UNATTENDED";

/// omp's options that name an extension.
const EXTENSION_FLAGS: [&str; 4] = ["-e", "--extension", "--hook", "--trusted-extension"];

fn strings(args: &[&str]) -> impl Iterator<Item = String> {
    args.iter().map(|a| (*a).to_owned())
}

/// Whether `arg` is `flag` or `flag=<value>`.
fn is_flag(arg: &str, flag: &str) -> bool {
    arg.strip_prefix(flag)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
}

/// Where `lucid` stops looking for its own flags in the user's arguments: at the first `--`, or at the
/// end.
pub fn passthru_end(args: &[String]) -> usize {
    args.iter().position(|a| a == "--").unwrap_or(args.len())
}

/// omp's options that never take the argument after them as their value, whatever it is.
/// `tests/looser.rs` compares them with omp's own tables, as `export.ts` read them.
pub const NO_VALUE: [&str; 39] = [
    "--help",
    "-h",
    "--version",
    "-v",
    "--allow-home",
    "--continue",
    "-c",
    "--from-claude",
    "--from-codex",
    "--from-agy",
    "--no-session",
    "--no-tools",
    "--no-lsp",
    "--no-pty",
    "--no-judge",
    "--no-spotlight",
    "--offline",
    "--hide-thinking",
    "--advisor",
    "--wait-async",
    "--external-thinking",
    "--prewalk",
    "--no-prewalk",
    "--plan-yolo",
    "--print",
    "-p",
    "--print-thoughts",
    "--no-extensions",
    "--no-skills",
    "--no-rules",
    "--no-context-files",
    "--no-title",
    "--no-ui",
    "--auto-approve",
    "--yolo",
    // These take a value only when it does not start with `-`.
    "--resume",
    "-r",
    "--session",
    "--restore",
];

/// Whether `arg`, as the argument before another one, is an option that may take it as its value.
fn may_take(arg: &str) -> bool {
    arg.starts_with('-') && arg != "--" && !arg.contains('=') && !NO_VALUE.contains(&arg)
}

/// Where omp stops reading options in the user's arguments. A `--` ends them, unless the argument before
/// it is an option that may take it as its value (`--model -- -e x`: omp reads on after the `--`). An
/// option counts as one that may, unless it holds its value (`--model=x`), is one of omp's options without a value, or is
/// itself a `--` that was taken as a value: an option this program does not know moves the end later,
/// never earlier.
pub fn options_end(args: &[String]) -> usize {
    (0..args.len())
        .find(|&i| args[i] == "--" && !(i > 0 && may_take(&args[i - 1])))
        .unwrap_or(args.len())
}

/// One start of `lucid acp`.
#[derive(Debug, Clone, Copy)]
pub struct AcpArgv<'a> {
    /// The repo root.
    pub repo: &'a str,
    /// `--isolate`: omp also gets the isolation overlay.
    pub isolate: bool,
}

/// The omp arguments of `lucid acp`: `acp`, the session's extensions and settings, the isolation
/// overlay when asked, then the policy. A settings overlay goes in only when it is on disk, because omp
/// ends on a `--config` file that is missing.
///
/// # Errors
/// [`SessionRefusal`] when a protecting file is missing.
pub fn build_acp_args(
    o: &AcpArgv<'_>,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, SessionRefusal> {
    let AcpArgv { repo, isolate } = *o;
    let a = assets(repo);
    let kind = terminal_session();
    let configs: Vec<String> = [&a.acp_config, &a.cache_config, &a.browser_approval]
        .into_iter()
        .filter(|c| exists(c))
        .cloned()
        .collect();
    let session = session_args(
        &SessionStart {
            repo,
            protects: &kind.protects,
            convenience: &kind.convenience,
            agent_tools: None,
            configs: &configs,
        },
        exists,
    )?;
    let mut args = vec!["acp".to_owned()];
    args.extend(session);
    if isolate {
        args.extend(["--isolate".to_owned(), a.acp_config]);
    }
    args.extend(strings(&["--append-system-prompt", APPENDED_POLICY]));
    Ok(args)
}

/// The omp arguments of the session the browser panel starts (`--mode rpc`): those of `lucid acp`
/// without the `acp` word, then `passthru`. The panel's host passes `--mode rpc`, and `--resume <id>`
/// after it to go on with a session; nothing else is taken, so no option of the caller follows LUCID's
/// settings.
///
/// # Errors
/// [`SessionRefusal`] when a protecting file is missing, or when `passthru` is not one of the two.
pub fn build_rpc_args(
    repo: &str,
    passthru: &[String],
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, SessionRefusal> {
    let words: Vec<&str> = passthru.iter().map(String::as_str).collect();
    let known = match words[..] {
        ["--mode", "rpc"] => true,
        ["--mode", "rpc", "--resume", id] => !id.is_empty() && !id.starts_with('-'),
        _ => false,
    };
    if !known {
        return Err(SessionRefusal::new(
            "LUCID starts the browser panel's session with --mode rpc and, to go on with one, --resume <id>. It takes no other option there.".to_owned(),
        ));
    }
    let mut args = build_acp_args(
        &AcpArgv {
            repo,
            isolate: false,
        },
        exists,
    )?;
    args.remove(0);
    args.extend_from_slice(passthru);
    Ok(args)
}

/// One start of the session in a terminal.
#[derive(Debug, Clone, Copy)]
pub struct SessionArgv<'a> {
    /// The repo root.
    pub repo: &'a str,
    /// LUCID's welcome takes the place of omp's.
    pub welcome: bool,
    /// The user's arguments, without `lucid`'s own flags.
    pub passthru: &'a [String],
    /// The session of an attached engine ([`crate::policy::cli_master_session`]). `None`: no engine.
    pub engine: Option<&'a SessionKind>,
}

/// The omp arguments of the session in a terminal: the session's extensions with LUCID's look, the
/// policy, then the user's arguments. With an engine the extensions are the engine session's and the
/// policy is the desktop chat's. The prompt cache settings always load, the browser approval only with
/// the browser extension, the quiet start only with the welcome. When the user names settings files,
/// LUCID's session settings follow the user's options once more, because the last file wins.
///
/// # Errors
/// [`SessionRefusal`], and no session is started, when the user's options name settings and the end of
/// the options is not certain ([`settings_end_uncertain`], exit code 2), or when a protecting file is
/// missing.
pub fn build_session_args(
    o: &SessionArgv<'_>,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<String>, SessionRefusal> {
    if settings_end_uncertain(o.passthru) {
        return Err(SessionRefusal::usage(SETTINGS_END_REFUSAL));
    }
    let a = assets(o.repo);
    let end = options_end(o.passthru);
    let terminal = terminal_session();
    let kind = o.engine.unwrap_or(&terminal);
    let mut convenience = kind.convenience.clone();
    convenience.extend(["token_speed_extension", "lucid_theme_extension"]);
    if o.welcome {
        convenience.push("lucid_welcome_extension");
    }
    let mut configs = vec![a.cache_config];
    if convenience.contains(&"browser_extension") {
        configs.push(a.browser_approval);
    }
    if o.welcome && exists(&a.terminal_config) {
        configs.push(a.terminal_config);
    }
    let mut args = session_args(
        &SessionStart {
            repo: o.repo,
            protects: &kind.protects,
            convenience: &convenience,
            agent_tools: None,
            configs: &configs,
        },
        exists,
    )?;
    let own_settings = if o.passthru[..end].iter().any(|x| is_flag(x, "--config")) {
        args[args.len().saturating_sub(2)..].to_vec()
    } else {
        Vec::new()
    };
    let policy = if o.engine.is_some() {
        MASTER_APPENDED_POLICY
    } else {
        APPENDED_POLICY
    };
    args.extend(strings(&["--append-system-prompt", policy]));
    args.extend_from_slice(&o.passthru[..end]);
    args.extend(own_settings);
    args.extend_from_slice(&o.passthru[end..]);
    Ok(args)
}

/// The first option before [`options_end`] that names an extension, without its value: `-e`,
/// `--extension`, `--hook` or `--trusted-extension`. LUCID loads only its own extensions, so the session
/// is not started with one ([`foreign_extension_refusal`], exit code 2).
pub fn foreign_extension_flag(passthru: &[String]) -> Option<&'static str> {
    passthru[..options_end(passthru)]
        .iter()
        .find_map(|x| EXTENSION_FLAGS.into_iter().find(|f| is_flag(x, f)))
}

/// What the user reads for [`settings_end_uncertain`].
const SETTINGS_END_REFUSAL: &str = "LUCID's own settings have to be the last ones omp reads, and with --config among these arguments it cannot tell where they would go: where omp stops reading options is not certain. Put options that take a value before --config, and use `--` only right after a value.";

/// Whether the user's options name settings (`--config`) while the place where omp stops reading
/// options is not certain: a `--` follows an option that may take it as its value, the last argument
/// is such an option, or an argument starts with `--=`. LUCID's settings have to follow the user's and
/// still be read as settings, and there is then no place that is certain to be both.
pub fn settings_end_uncertain(passthru: &[String]) -> bool {
    let end = options_end(passthru);
    let options = &passthru[..end];
    options.iter().any(|x| is_flag(x, "--config"))
        && (end != passthru_end(passthru)
            || options.last().is_some_and(|x| may_take(x))
            || options.iter().any(|x| x.starts_with("--=")))
}

/// What the user reads for [`foreign_extension_flag`], without the program's prefix and line end.
pub fn foreign_extension_refusal(flag: &str) -> String {
    format!(
        "LUCID loads only its own extensions, so it does not take {flag}. In omp itself the option works as before."
    )
}

/// Removes `lucid`'s own `flag` from omp's arguments, only before the first `--`. Returns whether it was there,
/// and the arguments without it.
pub fn take_launcher_flag(args: &[String], flag: &str) -> (bool, Vec<String>) {
    let end = passthru_end(args);
    let mut rest: Vec<String> = args[..end].iter().filter(|a| *a != flag).cloned().collect();
    let found = rest.len() != end;
    rest.extend_from_slice(&args[end..]);
    (found, rest)
}

/// `String.prototype.trim`: Rust's `trim` without U+0085, with U+FEFF.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}

/// Whether the variable `name` holds one of `words`, whatever the case and the blanks around it.
fn env_is(env: &Env, name: &str, words: &[&str]) -> bool {
    let value = js_trim(env.get(name).map_or("", String::as_str));
    words.iter().any(|w| value.eq_ignore_ascii_case(w))
}

/// Whether a person is there to answer the web gate, and the arguments without `--attended`. The
/// session is unattended unless `--attended` or `LUCID_ATTENDED=1|on|true` says otherwise.
pub fn attended(env: &Env, passthru: &[String]) -> (bool, Vec<String>) {
    let (found, rest) = take_launcher_flag(passthru, "--attended");
    (
        found || env_is(env, "LUCID_ATTENDED", &["1", "on", "true"]),
        rest,
    )
}

/// Whether the session attaches to an engine, and the arguments without `--no-engine`. It does unless
/// `--no-engine` or the off switch in the environment (`0`, `off` or `false`) says otherwise.
pub fn engine_wanted(env: &Env, passthru: &[String]) -> (bool, Vec<String>) {
    let (found, rest) = take_launcher_flag(passthru, "--no-engine");
    let off = env_is(env, ENGINE_SWITCH, &["0", "off", "false"]);
    (!off && !found, rest)
}

/// The off switch of the attach, under the name the TypeScript launcher reads.
const ENGINE_SWITCH: &str = "LUCID_TUI_ENGINE";

#[cfg(test)]
mod tests {
    use lucid_base::repo_root::join_path;

    use super::*;
    use crate::policy::{EngineKind, cli_master_session};
    use crate::session_args::Protecting;

    const REPO: &str = "/opt/lucid";
    const ACP: AcpArgv<'static> = AcpArgv {
        repo: REPO,
        isolate: false,
    };

    fn all(_: &str) -> bool {
        true
    }
    fn list(args: &[&str]) -> Vec<String> {
        strings(args).collect()
    }
    /// The values after each `flag`.
    fn values(args: &[String], flag: &str) -> Vec<String> {
        args.windows(2)
            .filter(|w| w[0] == flag)
            .map(|w| w[1].clone())
            .collect()
    }
    fn trusted(args: &[String]) -> Vec<String> {
        values(args, "--trusted-extension")
    }
    fn configs(args: &[String]) -> Vec<String> {
        values(args, "--config")
    }
    fn convenience(args: &[String]) -> Vec<String> {
        values(args, "--lucid-extensions")
            .first()
            .map(|v| v.split(',').map(str::to_owned).collect())
            .unwrap_or_default()
    }
    fn session_config() -> String {
        join_path(&[REPO, "harness", "omp", "session_config.yml"])
    }
    fn start(o: &SessionArgv<'_>, passthru: &[&str]) -> Vec<String> {
        let passthru = list(passthru);
        build_session_args(
            &SessionArgv {
                passthru: &passthru,
                ..*o
            },
            &all,
        )
        .expect("starts")
    }
    const PLAIN: SessionArgv<'static> = SessionArgv {
        repo: REPO,
        welcome: false,
        passthru: &[],
        engine: None,
    };
    const WELCOME: SessionArgv<'static> = SessionArgv {
        welcome: true,
        ..PLAIN
    };
    /// Without the welcome.
    fn session(passthru: &[&str], engine: Option<&SessionKind>) -> Vec<String> {
        start(&SessionArgv { engine, ..PLAIN }, passthru)
    }
    fn env(pairs: &[(&str, &str)]) -> Env {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    // "buildAcpArgs reproduces the exact gated command (gate first, policy last)".
    #[test]
    fn acp_is_the_gated_command_gate_first_policy_last() {
        let a = assets(REPO);
        let args = build_acp_args(&ACP, &all).expect("starts");
        assert_eq!(args[0], "acp");
        assert_eq!(trusted(&args)[0], a.gate);
        assert!(
            trusted(&args)
                .last()
                .is_some_and(|t| t.ends_with("session_guard_extension.ts"))
        );
        let providers = ["asksage_extension", "azure_entra_extension"];
        assert_eq!(convenience(&args), providers);
        assert_eq!(convenience(&session(&[], None))[..2], providers);
        assert_eq!(args[args.len() - 2], "--append-system-prompt");
        assert_eq!(args[args.len() - 1], APPENDED_POLICY);
        assert_eq!(
            configs(&args),
            [
                a.acp_config,
                a.cache_config,
                a.browser_approval,
                session_config()
            ]
        );
        assert!(!args.contains(&"--isolate".to_owned()));
        assert!(!args.contains(&"-e".to_owned()));
    }

    #[test]
    fn acp_leaves_out_a_settings_overlay_that_is_not_on_disk() {
        let a = assets(REPO);
        let args = build_acp_args(&ACP, &|p| p != a.acp_config && p != a.browser_approval)
            .expect("starts");
        assert_eq!(configs(&args), [a.cache_config, session_config()]);
    }

    // "--isolate adds the isolation overlay; omitted otherwise".
    #[test]
    fn isolate_adds_the_isolation_overlay() {
        let args = build_acp_args(
            &AcpArgv {
                isolate: true,
                ..ACP
            },
            &all,
        )
        .expect("starts");
        let at = args
            .iter()
            .position(|a| a == "--isolate")
            .expect("--isolate");
        assert_eq!(args[at + 1], assets(REPO).acp_config);
        assert_eq!(args[at + 2], "--append-system-prompt");
    }

    // "buildRpcArgs is the ACP session's gated argv without `acp`, with the native host's args last".
    #[test]
    fn rpc_is_the_acp_command_without_the_word_with_the_hosts_arguments_last() {
        let a = assets(REPO);
        let passthru = list(&["--mode", "rpc", "--resume", "s1"]);
        let args = build_rpc_args(REPO, &passthru, &all).expect("starts");
        assert_eq!(args[..2], ["--trusted-extension".to_owned(), a.gate]);
        assert!(!args.contains(&"acp".to_owned()));
        assert!(trusted(&args)[1].ends_with("mcp_result_gate.ts"));
        assert_eq!(
            configs(&args),
            [
                a.acp_config,
                a.cache_config,
                a.browser_approval,
                session_config()
            ]
        );
        assert!(args.contains(&APPENDED_POLICY.to_owned()));
        assert_eq!(args[args.len() - 4..], passthru[..]);
        let mut acp = build_acp_args(&ACP, &all).expect("starts");
        acp.remove(0);
        assert_eq!(args[..acp.len()], acp[..]);
    }

    // "buildTuiArgs reproduces the gated command WITHOUT the acp subcommand (gate first, passthru last)".
    #[test]
    fn the_session_is_the_gated_command_without_the_acp_word() {
        let args = session(&["--model", "haiku", "-p", "hi"], None);
        assert!(!args.contains(&"acp".to_owned()));
        assert_eq!(trusted(&args)[0], assets(REPO).gate);
        assert!(convenience(&args).contains(&"asksage_extension".to_owned()));
        let p = args
            .iter()
            .position(|a| a == "--append-system-prompt")
            .expect("the policy");
        assert_eq!(args[p + 1], APPENDED_POLICY);
        assert_eq!(
            args[args.len() - 4..],
            list(&["--model", "haiku", "-p", "hi"])
        );
        assert!(p + 1 < args.len() - 4);
    }

    // "buildTuiArgs adds the theme by name (gate first, policy after the extensions, passthru last)".
    #[test]
    fn the_session_has_the_theme_by_name() {
        let args = session(&["-p", "hi"], None);
        assert_eq!(trusted(&args)[0], assets(REPO).gate);
        assert!(convenience(&args).contains(&"lucid_theme_extension".to_owned()));
        let at = |f: &str| args.iter().position(|a| a == f).expect(f);
        assert!(at("--lucid-extensions") < at("--append-system-prompt"));
        assert_eq!(args[args.len() - 2..], list(&["-p", "hi"]));
        let acp = build_acp_args(&ACP, &all).expect("starts");
        assert!(!convenience(&acp).contains(&"lucid_theme_extension".to_owned()));
    }

    // "buildTuiArgs with the welcome: after gate and theme, with the quiet overlay before LUCID's session
    // settings".
    #[test]
    fn the_welcome_comes_after_the_theme_with_the_quiet_overlay_before_the_session_settings() {
        let a = assets(REPO);
        let args = start(&WELCOME, &["-p", "hi"]);
        assert_eq!(trusted(&args)[0], a.gate);
        let names = convenience(&args);
        assert_eq!(
            names[names.len() - 2..],
            ["lucid_theme_extension", "lucid_welcome_extension"]
        );
        assert_eq!(
            configs(&args),
            [
                a.cache_config.clone(),
                a.terminal_config.clone(),
                session_config()
            ]
        );
        assert!(args.contains(&"--append-system-prompt".to_owned()));
        assert_eq!(args[args.len() - 2..], list(&["-p", "hi"]));
        // The quiet overlay is left out when it is not on disk: omp ends on a missing settings file.
        let without = build_session_args(
            &SessionArgv {
                repo: REPO,
                welcome: true,
                passthru: &[],
                engine: None,
            },
            &|p| p != a.terminal_config,
        )
        .expect("starts");
        assert_eq!(configs(&without), [a.cache_config, session_config()]);
    }

    // "buildTuiArgs without the welcome has only LUCID's session settings".
    #[test]
    fn without_the_welcome_only_the_cache_and_session_settings() {
        assert_eq!(
            configs(&session(&[], None)),
            [assets(REPO).cache_config, session_config()]
        );
    }

    // "LUCID's session settings follow the user's own --config, before a `--`".
    #[test]
    fn the_session_settings_follow_the_users_own_config_before_a_double_dash() {
        let args = session(
            &["--config", "/mine.yml", "--", "--config is a word here"],
            None,
        );
        assert_eq!(
            configs(&args),
            [
                assets(REPO).cache_config,
                session_config(),
                "/mine.yml".to_owned(),
                session_config()
            ]
        );
        assert_eq!(
            args[args.len() - 2..],
            list(&["--", "--config is a word here"])
        );
        let short = session(&["--config=/mine.yml"], None);
        assert_eq!(
            short[short.len() - 3..],
            [
                "--config=/mine.yml".to_owned(),
                "--config".to_owned(),
                session_config()
            ]
        );
        // After a `--`, and a longer option, are not the user's settings.
        for other in [&["--", "--config", "/x.yml"][..], &["--configure"][..]] {
            assert_eq!(
                configs(&session(other, None)).len(),
                2 + usize::from(other.len() == 3)
            );
        }
    }

    // "P-TUI.1 Ruling 4: browser_approval.yml rides the tui argv exactly when browser_extension does".
    #[test]
    fn the_browser_approval_goes_with_the_browser_extension() {
        let a = assets(REPO);
        let engine = |name: &'static str| SessionKind {
            protects: vec![Protecting::McpResultGate],
            convenience: vec![name],
        };
        assert_eq!(
            configs(&session(&[], Some(&engine("browser_extension")))),
            [a.cache_config.clone(), a.browser_approval, session_config()]
        );
        let plain = [a.cache_config, session_config()];
        assert_eq!(
            configs(&session(&[], Some(&engine("fleet_extension")))),
            plain
        );
        assert_eq!(configs(&session(&[], None)), plain);
    }

    #[test]
    fn with_an_engine_the_extensions_are_the_engines_and_the_policy_is_the_chats() {
        let plan = cli_master_session(EngineKind {
            window: true,
            creator: false,
            code_graph: false,
        });
        let args = start(
            &SessionArgv {
                engine: Some(&plan.session),
                ..WELCOME
            },
            &["-p", "hi"],
        );
        let names = convenience(&args);
        assert!(names.contains(&"browser_extension".to_owned()));
        assert!(!names.contains(&"secret_intake_extension".to_owned()));
        assert_eq!(
            names[names.len() - 3..],
            [
                "token_speed_extension",
                "lucid_theme_extension",
                "lucid_welcome_extension"
            ]
        );
        assert!(
            trusted(&args)
                .iter()
                .any(|t| t.ends_with("vault_redact_extension.ts"))
        );
        assert_eq!(
            values(&args, "--append-system-prompt"),
            [MASTER_APPENDED_POLICY]
        );
    }

    // `tui_cache_bytes.test.ts` C3: "two launches in different folders and session envs give identical
    // policy and overlay bytes". The builders take no environment and no working folder.
    #[test]
    fn the_policy_holds_no_byte_of_one_start() {
        let start = |repo: &str| {
            build_session_args(
                &SessionArgv {
                    repo,
                    welcome: true,
                    passthru: &[],
                    engine: None,
                },
                &all,
            )
            .expect("starts")
        };
        let one = values(&start("/work/alpha"), "--append-system-prompt");
        assert_eq!(one.len(), 1);
        assert_eq!(values(&start("/work/beta"), "--append-system-prompt"), one);
        assert!(!one[0].contains("/work/"));
    }

    // A `--` that omp reads as the value of the option before it does not end the options.
    #[test]
    fn a_double_dash_that_is_an_options_value_does_not_end_the_options() {
        for (args, end) in [
            (&["-p", "x", "--", "-e"][..], 2),
            (&["--model", "--", "-e", "x"][..], 4),
            (&["--model", "--", "--", "-e"][..], 2),
            (&["--model=x", "--", "-e"][..], 1),
            (&["--resume", "--", "-e"][..], 1),
            (&["--", "--model", "--"][..], 0),
            (&["--new-option", "--", "x"][..], 3),
            (&["-e", "--"][..], 2),
            (&[][..], 0),
        ] {
            assert_eq!(options_end(&list(args)), end, "{args:?}");
        }
        assert_eq!(
            foreign_extension_flag(&list(&["--model", "--", "-e", "x"])),
            Some("-e")
        );
        assert_eq!(
            foreign_extension_flag(&list(&["--append-system-prompt", "--", "--hook=/x.ts"])),
            Some("--hook")
        );
        // The user's settings where no place is certain to be after them and still be read as settings:
        // no session is started.
        for uncertain in [
            &["--model", "--", "--config", "/mine.yml"][..],
            &["--config", "/mine.yml", "--plan", "--", "x"][..],
            &["--config", "/mine.yml", "-", "--"][..],
            &["--config", "/mine.yml", "--lucid-extensions", "--"][..],
            &["--config", "/mine.yml", "--=x"][..],
            &["--config=/mine.yml", "--="][..],
            &["--config", "/mine.yml", "--model"][..],
            &["--config"][..],
        ] {
            let passthru = list(uncertain);
            let o = SessionArgv {
                passthru: &passthru,
                ..PLAIN
            };
            let refusal = build_session_args(&o, &all).expect_err("no start");
            assert_eq!(refusal.to_string(), SETTINGS_END_REFUSAL, "{uncertain:?}");
            assert_eq!(refusal.exit_code(), 2);
        }
        for certain in [
            &["--config", "/mine.yml", "--", "x"][..],
            &["--config", "/mine.yml", "-p", "--", "--plan", "--"][..],
            &["--config=/mine.yml"][..],
            &["--model", "--", "x"][..],
            &["--=x"][..],
        ] {
            assert!(!settings_end_uncertain(&list(certain)), "{certain:?}");
        }
    }

    #[test]
    fn the_panels_session_takes_only_its_hosts_two_argument_lists() {
        assert!(build_rpc_args(REPO, &list(&["--mode", "rpc"]), &all).is_ok());
        for other in [
            &["--mode", "rpc", "--config", "u.yml"][..],
            &["--mode", "rpc", "--resume", "s1", "--config", "u.yml"][..],
            &["--mode", "rpc", "--resume", "-e"][..],
            &["--mode", "rpc", "--resume", ""][..],
            &["--mode", "rpc", "--resume"][..],
            &["--mode", "rpc", "-e", "/x.ts"][..],
            &["--mode", "rpc-ui"][..],
            &["--mode=rpc"][..],
            &[][..],
        ] {
            let refusal = build_rpc_args(REPO, &list(other), &all).expect_err("no start");
            assert_eq!(
                refusal.to_string(),
                "LUCID starts the browser panel's session with --mode rpc and, to go on with one, --resume <id>. It takes no other option there.",
                "{other:?}"
            );
        }
    }

    #[test]
    fn a_missing_protecting_file_starts_no_mode() {
        let gone = |p: &str| !p.ends_with("mcp_result_gate.ts");
        let none = SessionArgv {
            repo: REPO,
            welcome: true,
            passthru: &[],
            engine: None,
        };
        for refusal in [
            build_acp_args(&ACP, &gone),
            build_rpc_args(REPO, &list(&["--mode", "rpc"]), &gone),
            build_session_args(&none, &gone),
        ] {
            let text = refusal.expect_err("no start").to_string();
            assert!(text.contains("(mcp_result_gate)"), "{text}");
        }
    }

    // `runTui`: "a user's own extension flag is refused" (the flag that is named, and where it counts).
    #[test]
    fn an_extension_option_before_a_double_dash_is_named() {
        for (args, flag) in [
            (&["-p", "hi", "-e", "/x.ts"][..], Some("-e")),
            (&["--extension=/x.ts"][..], Some("--extension")),
            (&["--hook", "/x.ts"][..], Some("--hook")),
            (
                &["--trusted-extension=/a=b.ts"][..],
                Some("--trusted-extension"),
            ),
            (&["--model", "x", "--hook=", "-e"][..], Some("--hook")),
            (&["-p", "x", "--", "-e", "/x.ts"][..], None),
            (
                &["-extension", "--extensions", "-ex", "--hooks=1"][..],
                None,
            ),
            (&[][..], None),
        ] {
            assert_eq!(foreign_extension_flag(&list(args)), flag, "{args:?}");
        }
        assert_eq!(
            foreign_extension_refusal("--hook"),
            "LUCID loads only its own extensions, so it does not take --hook. In omp itself the option works as before."
        );
    }

    // "P-TUI.1 Addendum 2: lucid tui is unattended by default; --attended or LUCID_ATTENDED=1 opts back in".
    #[test]
    fn unattended_unless_the_flag_or_the_variable_says_otherwise() {
        let hi = list(&["-p", "hi"]);
        assert_eq!(attended(&env(&[]), &hi), (false, hi.clone()));
        assert_eq!(
            attended(&env(&[]), &list(&["--attended", "-p", "hi"])),
            (true, hi.clone())
        );
        for on in ["1", "on", "TRUE", " true\n"] {
            assert!(attended(&env(&[("LUCID_ATTENDED", on)]), &hi).0, "{on:?}");
        }
        for off in ["", "0", "yes", "1 1", "ones"] {
            assert!(
                !attended(&env(&[("LUCID_ATTENDED", off)]), &hi).0,
                "{off:?}"
            );
        }
        // A value omp's variable was started with never opts in.
        assert!(!attended(&env(&[(UNATTENDED_ENV, "0")]), &[]).0);
    }

    // "P-TUI.1: --attended and --no-engine after `--` reach omp untouched".
    #[test]
    fn the_own_flags_after_a_double_dash_reach_omp() {
        let args = list(&["-p", "x", "--", "--attended", "--no-engine"]);
        let (is_attended, rest) = attended(&env(&[]), &args);
        let (wanted, rest) = engine_wanted(&env(&[]), &rest);
        assert!(!is_attended);
        assert!(wanted);
        assert_eq!(rest, args);
        let (found, rest) =
            take_launcher_flag(&list(&["--attended", "--", "--attended"]), "--attended");
        assert!(found);
        assert_eq!(rest, list(&["--", "--attended"]));
    }

    // `tui_attach.test.ts` A5, the part that is arguments: the off switch.
    #[test]
    fn the_engine_is_wanted_unless_the_flag_or_the_variable_says_otherwise() {
        let hi = list(&["-p", "hi"]);
        assert_eq!(engine_wanted(&env(&[]), &hi), (true, hi.clone()));
        assert_eq!(
            engine_wanted(
                &env(&[]),
                &list(&["-p", "--no-engine", "hi", "--no-engine"])
            ),
            (false, hi.clone())
        );
        for off in ["0", "off", "False", " 0 "] {
            assert!(
                !engine_wanted(&env(&[(ENGINE_SWITCH, off)]), &hi).0,
                "{off:?}"
            );
        }
        for on in ["", "1", "no"] {
            assert!(engine_wanted(&env(&[(ENGINE_SWITCH, on)]), &hi).0, "{on:?}");
        }
    }
}
