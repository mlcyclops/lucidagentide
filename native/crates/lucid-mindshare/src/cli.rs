// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Command-line parsing and the process context.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Write;
use std::path::PathBuf;

use crate::commands::{self, Enroll, Format, Guard, Run};
use crate::error::Error;

/// Everything a command takes from its surroundings, so a test can run it against temporary folders.
pub struct Context {
    /// The LUCID home holding the knowledge graph: `$LUCID_MINDSHARE_HOME`, else `~/.omp`
    /// (`%USERPROFILE%\.omp` on Windows).
    pub omp_home: PathBuf,
    /// The knowledge graph passphrase from `LUCID_KG_PASSPHRASE`; `None` asks on the terminal without echo.
    pub passphrase: Option<String>,
    /// The recovery code from `LUCID_MINDSHARE_CODE`; `None` asks on the terminal without echo.
    pub code: Option<String>,
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Context")
            .field("omp_home", &self.omp_home)
            .field("passphrase", &self.passphrase.as_ref().map(|_| "<set>"))
            .field("code", &self.code.as_ref().map(|_| "<set>"))
            .finish()
    }
}

fn env_text(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

impl Context {
    /// The context of this process, from its environment.
    ///
    /// # Errors
    /// Neither `LUCID_MINDSHARE_HOME` nor the user's home folder is known.
    pub fn from_env() -> Result<Self, Error> {
        let home_var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let omp_home = std::env::var_os("LUCID_MINDSHARE_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os(home_var)
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".omp"))
            })
            .ok_or_else(|| Error::msg(format!("{home_var} is not set; set LUCID_MINDSHARE_HOME")))?;
        Ok(Self {
            omp_home,
            passphrase: env_text("LUCID_KG_PASSPHRASE"),
            code: env_text("LUCID_MINDSHARE_CODE"),
        })
    }
}

const USAGE: &str = "\
lucid-mindshare: keep the LUCID knowledge graph in sync between your machines through a folder

Usage:
  lucid-mindshare init --name <name> [--folder <dir>] [--kind laptop|desktop|headless] [--code-out <file>]
  lucid-mindshare join --name <name> [--folder <dir>] [--kind laptop|desktop|headless]
  lucid-mindshare sync [--dry-run] [--force]
  lucid-mindshare devices [--json] [--html <file>]
  lucid-mindshare status
  lucid-mindshare revoke <device id | name>

Environment:
  LUCID_KG_PASSPHRASE    knowledge graph passphrase (else asked without echo)
  LUCID_MINDSHARE_CODE   recovery code for join and revoke (else asked without echo)
  LUCID_MINDSHARE_HOME   LUCID home folder (default ~/.omp)

Quit LUCID before `sync`: the app keeps the graph in memory and would overwrite the merge.";

/// Flags with a value; every other `--flag` is a switch.
const VALUED: [&str; 5] = ["--name", "--folder", "--kind", "--code-out", "--html"];

#[derive(Debug, Default)]
struct Flags {
    values: BTreeMap<String, String>,
    switches: BTreeSet<String>,
    positionals: Vec<String>,
}

impl Flags {
    fn parse(args: &[String]) -> Result<Self, Error> {
        let mut flags = Self::default();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            if !arg.starts_with("--") {
                flags.positionals.push(arg.clone());
                continue;
            }
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (arg.as_str(), None),
            };
            if VALUED.contains(&name) {
                let value = match inline {
                    Some(value) => value,
                    None => iter
                        .next()
                        .cloned()
                        .ok_or_else(|| Error::msg(format!("{name} needs a value")))?,
                };
                flags.values.insert(name.to_owned(), value);
            } else if inline.is_some() {
                return Err(Error::msg(format!("{name} takes no value")));
            } else {
                flags.switches.insert(name.to_owned());
            }
        }
        Ok(flags)
    }

    fn value(&mut self, name: &str) -> Option<String> {
        self.values.remove(name)
    }

    fn switch(&mut self, name: &str) -> bool {
        self.switches.remove(name)
    }

    fn positional(&mut self) -> Option<String> {
        (!self.positionals.is_empty()).then(|| self.positionals.remove(0))
    }

    fn enroll(&mut self) -> Result<Enroll, Error> {
        Ok(Enroll {
            name: self.value("--name").ok_or_else(|| Error::msg("--name <name> is required"))?,
            folder: self.value("--folder").map(PathBuf::from),
            kind: self.value("--kind"),
        })
    }

    /// Anything not taken by the command is an error.
    fn finish(self) -> Result<(), Error> {
        let extra = self
            .values
            .into_keys()
            .chain(self.switches)
            .chain(self.positionals)
            .next();
        match extra {
            Some(arg) => Err(Error::msg(format!(
                "unexpected argument '{arg}'; run `lucid-mindshare help`"
            ))),
            None => Ok(()),
        }
    }
}

fn print(out: &mut dyn Write, text: &str) -> Result<(), Error> {
    writeln!(out, "{text}").map_err(|e| Error::Io("stdout".to_owned(), e))
}

/// Runs one command line (without the program name), writing its output to `out`.
///
/// # Errors
/// Any failure, as a one-line reason: bad arguments, a locked or missing knowledge graph, a wrong passphrase or
/// recovery code, an unreachable folder, or LUCID running when `sync` would write the store.
pub fn run(args: &[String], ctx: &Context, out: &mut dyn Write) -> Result<(), Error> {
    let Some((command, rest)) = args.split_first() else {
        return print(out, USAGE);
    };
    let mut flags = Flags::parse(rest)?;
    match command.as_str() {
        "init" => {
            let enroll = flags.enroll()?;
            let code_out = flags.value("--code-out").map(PathBuf::from);
            flags.finish()?;
            commands::init(ctx, &enroll, code_out.as_deref(), out)
        }
        "join" => {
            let enroll = flags.enroll()?;
            flags.finish()?;
            commands::join(ctx, &enroll, out)
        }
        "sync" => {
            let run = if flags.switch("--dry-run") { Run::DryRun } else { Run::Apply };
            let guard = if flags.switch("--force") { Guard::Force } else { Guard::Respect };
            flags.finish()?;
            commands::sync(ctx, run, guard, out)
        }
        "devices" => {
            let format = if flags.switch("--json") { Format::Json } else { Format::Table };
            let html = flags.value("--html").map(PathBuf::from);
            flags.finish()?;
            commands::show_devices(ctx, format, html.as_deref(), out)
        }
        "status" => {
            flags.finish()?;
            commands::status(ctx, out)
        }
        "revoke" => {
            let target = flags
                .positional()
                .ok_or_else(|| Error::msg("revoke needs a device id or name"))?;
            flags.finish()?;
            commands::revoke(ctx, &target, out)
        }
        "help" | "--help" | "-h" => print(out, USAGE),
        "version" | "--version" | "-V" => print(out, concat!("lucid-mindshare ", env!("CARGO_PKG_VERSION"))),
        other => Err(Error::msg(format!(
            "unknown command '{other}'; run `lucid-mindshare help`"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn flags_take_values_both_ways_and_refuse_leftovers() {
        let mut flags = Flags::parse(&args(&["--name", "Mac", "--folder=/tmp/x", "--force", "extra"])).unwrap();
        assert_eq!(flags.value("--name").as_deref(), Some("Mac"));
        assert_eq!(flags.value("--folder").as_deref(), Some("/tmp/x"));
        assert!(flags.switch("--force"));
        assert!(!flags.switch("--dry-run"));
        assert_eq!(flags.positional().as_deref(), Some("extra"));
        flags.finish().unwrap();
        assert!(Flags::parse(&args(&["--name"])).is_err());
        assert!(Flags::parse(&args(&["--force=yes"])).is_err());
        assert!(Flags::parse(&args(&["--bogus"])).unwrap().finish().is_err());
    }

    #[test]
    fn unknown_commands_fail_and_help_prints_usage() {
        let ctx = Context {
            omp_home: PathBuf::from("/nonexistent"),
            passphrase: None,
            code: None,
        };
        let mut out: Vec<u8> = Vec::new();
        assert!(run(&args(&["frobnicate"]), &ctx, &mut out).is_err());
        run(&args(&["help"]), &ctx, &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("lucid-mindshare sync"));
        assert!(format!("{ctx:?}").contains("omp_home"));
    }
}
