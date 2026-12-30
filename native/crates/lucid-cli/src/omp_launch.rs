// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The argv that starts omp (port of `bunFlags`, `ompLaunchArgv`, `ompLaunch` and `ompSessionLaunch` of
//! `desktop/omp_bin.ts`, ADR-0838 and ADR-0858).
//!
//! omp is installed as a script with a Bun shebang. Started as it is, Bun would load the `bunfig.toml`
//! and the dotenv files of the folder it starts in. So LUCID starts the script on its own Bun:
//! `<bun> --config=<start>/bunfig.toml --no-env-file --tsconfig-override=<start>/tsconfig.json --preload
//! <repo>/harness/omp/start_preload.ts <script>`, where `<start>` is the start folder
//! ([`crate::start_folder`]). A launcher that cannot be read this way (no Bun, not a Bun script) starts
//! as `[omp]`, and then a project whose env files name what only the user may name is refused.
//!
//! On Windows the shim is `omp.exe` beside `omp.bunx`, which names the script. An `omp.exe` with such a file
//! is started only as that script on LUCID's Bun, never as it is.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use lucid_base::repo_root::join_path;

use crate::repo::Env;
use crate::start_folder::{
    StartFolderError, assert_no_project_values, head_length, in_workspace, is_js_space, platform,
    resolve, start_bunfig, start_tsconfig, work_folders,
};

/// Bun's flags that keep a process from reading the working folder's `bunfig.toml` and dotenv files.
/// `config`: LUCID's empty `bunfig.toml`. Bun does not start when that file is missing.
pub fn bun_isolation(config: &str) -> [String; 2] {
    [format!("--config={config}"), "--no-env-file".to_owned()]
}

/// Bun's flags for a LUCID script that starts in the user's folder: none of that folder's `bunfig.toml`,
/// dotenv files and `tsconfig.json` is read. `start`: the start folder, which holds the two empty files.
pub fn bun_flags(start: &str) -> [String; 3] {
    let [config, no_env] = bun_isolation(&start_bunfig(start));
    let tsconfig = format!("--tsconfig-override={}", start_tsconfig(start));
    [config, no_env, tsconfig]
}

/// The script a `.bunx` file names, relative to the folder above the shim's: its UTF-16LE text starts with
/// that path, a quote, a NUL and `bun`.
fn bunx_script(head: &[u8]) -> Option<String> {
    let units = head
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]));
    let text: String = char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    let (path, rest) = text.split_at(text.find(['"', '\0'])?);
    let after = rest.strip_prefix("\"\0bun")?;
    let whole_word = !after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
    (!path.is_empty() && whole_word).then(|| path.to_owned())
}

/// [`shim_script`] on Windows: `<dir>\bin\omp.exe` beside `omp.bunx`.
fn windows_shim_script(bin: &str) -> Option<String> {
    let path = Path::new(bin);
    path.extension().filter(|e| e.eq_ignore_ascii_case("exe"))?;
    let mut head = Vec::with_capacity(512);
    File::open(path.with_extension("bunx"))
        .ok()?
        .take(512)
        .read_to_end(&mut head)
        .ok()?;
    let named = bunx_script(&head)?;
    let script = resolve(path.parent()?.parent()?.to_str()?, &[&named]);
    let js = Path::new(&script).extension().is_some_and(|e| {
        ["js", "cjs", "mjs"]
            .iter()
            .any(|x| e.eq_ignore_ascii_case(x))
    });
    (js && Path::new(&script).is_file()).then_some(script)
}

/// The script a Bun shim for omp runs, or `None`: `bin` links to, or is a copy of, a script with a Bun
/// shebang; on Windows [`windows_shim_script`].
fn shim_script(bin: &str) -> Option<String> {
    const SHEBANG: &[u8] = b"#!/usr/bin/env bun";
    if cfg!(windows) {
        return windows_shim_script(bin);
    }
    let target = std::fs::canonicalize(bin)
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok())
        .unwrap_or_else(|| bin.to_owned());
    let mut head = Vec::with_capacity(64);
    File::open(&target)
        .ok()?
        .take(64)
        .read_to_end(&mut head)
        .ok()?;
    // A byte order mark before the shebang does not count, as the TypeScript's decoder drops it.
    let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&head);
    let after = text.strip_prefix(SHEBANG)?;
    String::from_utf8_lossy(after)
        .chars()
        .next()
        .is_some_and(is_js_space)
        .then_some(target)
}

/// May this user run `path`? The system's own answer (`access(X_OK)`): a `noexec` mount and an access
/// list change it, and the file's mode does not show them.
#[cfg(unix)]
fn may_run(path: &str) -> bool {
    rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

#[cfg(not(unix))]
fn may_run(_path: &str) -> bool {
    true
}

/// The argv that starts omp; its own arguments follow. With an absolute `bun` that is there and a `bin`
/// that is a Bun script: `[bun, --config=<config>, --no-env-file, <flags>, <script>]`. Anything else
/// starts as before: `[bin]`. `config`: LUCID's empty `bunfig.toml`; `flags`: further flags for Bun.
pub fn omp_launch_argv(
    bin: &str,
    bun: Option<&str>,
    config: &str,
    flags: &[String],
) -> Vec<String> {
    let bun = bun.filter(|b| Path::new(b).is_absolute() && Path::new(b).exists());
    let (Some(bun), Some(script)) = (bun, shim_script(bin)) else {
        return vec![bin.to_owned()];
    };
    std::iter::once(bun.to_owned())
        .chain(bun_isolation(config))
        .chain(flags.iter().cloned())
        .chain([script])
        .collect()
}

/// [`omp_launch_argv`] for the install `repo` and the start folder `start`: Bun also gets
/// `--tsconfig-override` and `--preload <repo>/harness/omp/start_preload.ts`, which covers what omp
/// starts of itself.
///
/// # Errors
/// [`StartFolderError`] when omp would start on Bun and a file of LUCID's own that the start needs is
/// missing or cannot be used: `start_preload.ts` (read) or `omp_bun` (run).
pub fn omp_launch(
    bin: &str,
    bun: Option<&str>,
    repo: &str,
    start: &str,
) -> Result<Vec<String>, StartFolderError> {
    let own = |name: &str| join_path(&[repo, "harness", "omp", name]);
    let preload = own("start_preload.ts");
    let flags = [
        format!("--tsconfig-override={}", start_tsconfig(start)),
        "--preload".to_owned(),
        preload.clone(),
    ];
    let argv = omp_launch_argv(bin, bun, &start_bunfig(start), &flags);
    if argv.len() > 1 {
        let program = own("omp_bun");
        let unusable = if File::open(&preload).is_err() {
            Some(preload)
        } else if !may_run(&program) {
            Some(program)
        } else {
            None
        };
        if let Some(file) = unusable {
            return Err(StartFolderError::new(format!(
                "omp was not started. Install LUCID again: its file {file} is missing or cannot be used."
            )));
        }
    }
    Ok(argv)
}

/// What a session start is made of.
#[derive(Debug, Clone, Copy)]
pub struct Session<'a> {
    /// The omp to start ([`crate::repo::resolve_omp`]).
    pub bin: &'a str,
    /// LUCID's Bun ([`crate::repo::launcher_bun`]), or none.
    pub bun: Option<&'a str>,
    /// The repo root.
    pub repo: &'a str,
    /// The start folder ([`crate::start_folder::lucid_start`]).
    pub start: &'a str,
    /// The workspace, absolute or relative to `cwd`.
    pub workspace: &'a str,
    /// The folder the user is in.
    pub cwd: &'a str,
    /// The environment the session starts with.
    pub env: &'a Env,
}

/// Would omp start without LUCID's flags where the TypeScript puts them on? `bin` is a Bun script and
/// there is no Bun it can be started on: a `bun` that is `None`, an empty name, not an absolute path, or
/// not a file this user can run. The TypeScript then starts it on the Bun it runs on itself. On Windows a
/// shim whose script cannot be told counts too: the TypeScript starts that one as it is.
fn flags_lost(bin: &str, bun: Option<&str>) -> bool {
    if cfg!(windows) {
        Path::new(bin).with_extension("bunx").exists()
            && (!bun_usable(bun) || shim_script(bin).is_none())
    } else {
        !bun_usable(bun) && shim_script(bin).is_some()
    }
}

/// May this start omp on `bun`? An absolute path to a file this user can run: `access(X_OK)`, the
/// system's own answer, so a `noexec` mount and an access list count. A `None`, an empty name, a
/// relative path and a path that names no runnable file are not one.
fn bun_usable(bun: Option<&str>) -> bool {
    bun.is_some_and(|b| {
        let path = Path::new(b);
        path.is_absolute() && path.is_file() && may_run(b)
    })
}

/// The whole argv of a session: [`omp_launch`], then omp's own `args` with the folder it works in
/// ([`in_workspace`]). A launcher that does not start on LUCID's Bun reads the env files of the folder
/// it works in, so such a start first checks the workspace and every folder a `--cwd` of `args` names
/// ([`work_folders`]).
///
/// # Errors
/// [`StartFolderError`] as [`omp_launch`] gives it, when `args` hold more than one `--cwd`, when `bin` is
/// a Bun script and there is no Bun to start it on, or when omp starts as `[bin]` and
/// [`assert_no_project_values`] refuses one of those folders.
pub fn omp_session_launch<S: AsRef<str>>(
    session: &Session<'_>,
    args: &[S],
) -> Result<Vec<String>, StartFolderError> {
    let Session { workspace, cwd, .. } = *session;
    let is_cwd = |a: &&str| *a == "--cwd" || a.starts_with("--cwd=");
    if args.iter().map(AsRef::as_ref).filter(is_cwd).count() > 1 {
        return Err(StartFolderError::new(
            "LUCID did not start the agent: --cwd is given more than once, so the folder the agent works in is not certain. Give it once.".to_owned(),
        ));
    }
    if flags_lost(session.bin, session.bun) {
        return Err(StartFolderError::new(
            "LUCID did not start the agent: omp is a Bun script, and there is no Bun to start it on with LUCID's flags. Set LUCID_BUN_BIN to Bun's absolute path.".to_owned(),
        ));
    }
    let mut whole = omp_launch(session.bin, session.bun, session.repo, session.start)?;
    if whole.len() == 1 {
        for folder in work_folders(args, workspace, cwd) {
            assert_no_project_values(&folder, session.env, platform())?;
        }
    }
    whole.extend(in_workspace(args, workspace, cwd));
    Ok(whole)
}

/// How many leading entries of a launch argv start omp: Bun, its flags and the script, or 1 for a
/// launcher run as it is.
pub fn omp_head_length<S: AsRef<str>>(argv: &[S]) -> usize {
    1 + argv.get(1..).map_or(0, head_length)
}

/// The omp entry in a launch argv (the script after Bun's flags, else the launcher itself): what the
/// sandbox grants read access for. `None` for an empty argv.
pub fn omp_entry_of<S: AsRef<str>>(argv: &[S]) -> Option<&str> {
    argv.get(omp_head_length(argv) - 1).map(AsRef::as_ref)
}

#[cfg(test)]
mod bunx_tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn a_bunx_file_names_a_script_only_when_bun_runs_it() {
        let cli = "pkg\\dist\\cli.js";
        let file = utf16(&format!("{cli}\"\0bun \0"));
        assert_eq!(bunx_script(&file).as_deref(), Some(cli));
        for no in ["a.js\"\0node ", "a.js\"\0bunx ", "\"\0bun ", "a.js bun", ""] {
            assert_eq!(bunx_script(&utf16(no)), None, "{no:?}");
        }
    }

    // What Windows runs: the shim of an install is never started as it is.
    #[cfg(windows)]
    #[test]
    fn a_bun_shim_starts_its_script_on_lucids_bun_or_not_at_all() {
        let root = std::env::temp_dir().join(format!("lucid-cli-bunx-{}", std::process::id()));
        let (bin, pkg) = (root.join("bin"), root.join("pkg"));
        std::fs::create_dir_all(&bin).expect("bin");
        std::fs::create_dir_all(&pkg).expect("pkg");
        let text = |p: std::path::PathBuf| p.into_os_string().into_string().expect("text");
        let script = text(pkg.join("cli.js"));
        std::fs::write(&script, "").expect("script");
        std::fs::write(bin.join("omp.bunx"), utf16("pkg\\cli.js\"\0bun \0")).expect("bunx");
        let omp = text(bin.join("omp.exe"));
        let bun = text(bin.join("bun.exe"));
        std::fs::write(&omp, "").expect("omp");
        std::fs::write(&bun, "").expect("bun");
        let argv = omp_launch_argv(&omp, Some(&bun), "c", &[]);
        assert_eq!(argv.last(), Some(&script));
        assert_eq!(
            argv[..3],
            [bun.clone(), "--config=c".into(), "--no-env-file".into()]
        );
        assert!(!flags_lost(&omp, Some(&bun)));
        assert!(flags_lost(&omp, None));
        std::fs::write(bin.join("omp.bunx"), "junk").expect("bunx");
        assert!(flags_lost(&omp, Some(&bun)));
        std::fs::remove_dir_all(root).expect("remove");
    }
}

// The paths and modes of these tests are those of Linux and macOS.
#[cfg(all(test, unix))]
mod tests {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    use serde_json::Value;

    use super::*;
    use crate::start_folder::start_folder;
    use crate::start_folder::testing::{Scratch, env, golden, strings};

    /// The made-up install of `native/fixtures/lucid-cli/export.ts`.
    struct Install {
        dir: Scratch,
        repo: String,
        start: String,
        shim: String,
        cli: String,
        plain: String,
        bun: String,
        ws: String,
        env: Env,
    }

    impl Install {
        fn new() -> Self {
            let dir = Scratch::new();
            for own in ["security_extension.ts", "start_preload.ts"] {
                dir.file(&format!("repo/harness/omp/{own}"), "", 0o644);
            }
            dir.file("repo/harness/omp/omp_bun", "", 0o755);
            let cli = dir.file(
                "repo/node_modules/pkg/dist/cli.js",
                "#!/usr/bin/env bun\n",
                0o755,
            );
            let shim = dir.path("repo/node_modules/.bin/omp");
            dir.dir("repo/node_modules/.bin");
            std::os::unix::fs::symlink(&cli, &shim).expect("link");
            let start = start_folder(&dir.path("data")).expect("start folder");
            Self {
                repo: dir.path("repo"),
                start,
                shim,
                cli,
                plain: dir.file("bin/omp", "#!/bin/sh\n", 0o755),
                bun: dir.file("runtimes/bun", "", 0o755),
                ws: dir.dir("ws"),
                env: env(&[("HOME", &dir.dir("home"))]),
                dir,
            }
        }

        fn start<'a>(&'a self, bin: &'a str, env: &'a Env, bun: Option<&'a str>) -> Session<'a> {
            Session {
                bin,
                bun,
                repo: &self.repo,
                start: &self.start,
                workspace: &self.ws,
                cwd: "/elsewhere",
                env,
            }
        }

        /// What starts omp, without omp's own arguments, or the refusal.
        fn session(&self, bin: &str, env: &Env, bun: Option<&str>) -> Value {
            match omp_session_launch::<&str>(&self.start(bin, env, bun), &[]) {
                Ok(argv) => Value::from(&argv[..omp_head_length(&argv)]),
                Err(e) => Value::from(format!("StartFolderError: {e}")),
            }
        }

        /// The launch argv and omp's own arguments.
        fn whole(&self, bun: Option<&str>, args: &[&str]) -> Value {
            let whole = omp_session_launch(&self.start(&self.shim, &self.env, bun), args);
            Value::from(whole.expect("launch"))
        }
    }

    fn chmod(path: &str, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
    }

    // The argv heads the TypeScript gives for the same install, with and without a Bun.
    #[test]
    fn the_launch_argv_is_the_one_the_typescript_gives_with_and_without_a_bun() {
        let i = Install::new();
        let golden = golden(&i.dir.root());
        let want = &golden["launch"];
        assert_eq!(want.as_object().expect("cases").len(), 12);
        let bun = Some(i.bun.as_str());
        let acp = ["acp", "-e", "x"];
        assert_eq!(i.whole(bun, &acp), want["with_bun"]);
        assert_eq!(i.whole(bun, &["--model", "m"]), want["session_with_bun"]);
        // A Bun that is not there, is not a file, or that this user cannot run is no Bun, and a Bun script
        // with no Bun is not started. The TypeScript starts it on the Bun it runs on; the Rust refuses.
        let no_bun = Value::from(
            "StartFolderError: LUCID did not start the agent: omp is a Bun script, and there is no Bun to start it on with LUCID's flags. Set LUCID_BUN_BIN to Bun's absolute path.",
        );
        assert_eq!(i.session(&i.shim, &i.env, Some("")), no_bun);
        let none = i.dir.path("runtimes/none");
        assert_eq!(i.session(&i.shim, &i.env, Some(&none)), no_bun);
        let not_a_file = i.dir.dir("runtimes/not-a-file");
        assert_eq!(i.session(&i.shim, &i.env, Some(&not_a_file)), no_bun);
        assert_eq!(i.session(&i.plain, &i.env, bun), want["not_a_shim"]);
        let with_bom = i
            .dir
            .file("bin/omp-with-bom", "\u{feff}#!/usr/bin/env bun\n", 0o755);
        assert_eq!(i.session(&with_bom, &i.env, bun), want["script_with_bom"]);

        i.dir.file("ws/.env", "OMP_SHELL_PREFIX=theirs\n", 0o644);
        // The Bun-script refusal comes before the project's env files are read, so a Bun script with no
        // Bun is refused for the Bun, not for the env file.
        assert_eq!(i.session(&i.shim, &i.env, Some("")), no_bun);
        assert_eq!(i.session(&i.shim, &i.env, bun), want["project_with_bun"]);
        let mut mine = i.env.clone();
        mine.insert("PI_SHELL_PREFIX".to_owned(), "mine".to_owned());
        assert_eq!(i.session(&i.shim, &mine, Some("")), no_bun);

        let program = join_path(&[&i.repo, "harness", "omp", "omp_bun"]);
        chmod(&program, 0o644);
        assert_eq!(
            i.session(&i.shim, &i.env, bun),
            want["program_not_executable"]
        );
        // The owner may not run it, though others may.
        chmod(&program, 0o677);
        assert_eq!(
            i.session(&i.shim, &i.env, bun),
            want["program_not_executable_by_its_owner"]
        );
        std::fs::remove_file(join_path(&[&i.repo, "harness", "omp", "start_preload.ts"]))
            .expect("remove");
        assert_eq!(i.session(&i.shim, &i.env, bun), want["no_preload"]);
    }

    // harness/launcher/lucid_acp.test.ts: "ADR-0838: a Bun-shim omp starts on LUCID's Bun with the project's
    // bunfig.toml and dotenv files unread".
    #[test]
    fn a_bun_shim_omp_starts_on_lucids_bun_with_the_flags_that_name_the_start_folder() {
        let i = Install::new();
        let launch = strings(&i.whole(Some(&i.bun), &["acp", "--trusted-extension"]));
        assert_eq!(
            launch[..9],
            [
                i.bun.clone(),
                format!("--config={}/bunfig.toml", i.start),
                "--no-env-file".to_owned(),
                format!("--tsconfig-override={}/tsconfig.json", i.start),
                "--preload".to_owned(),
                format!("{}/harness/omp/start_preload.ts", i.repo),
                i.cli.clone(),
                "acp".to_owned(),
                "--cwd".to_owned(),
            ]
        );
        assert_eq!(launch[9], i.ws);
        // The head and the entry of that argv (desktop/omp_bin.test.ts: "the omp entry and head of a launch argv").
        assert_eq!(omp_head_length(&launch), 7);
        assert_eq!(omp_entry_of(&launch), Some(i.cli.as_str()));
        let as_it_is = [i.plain.as_str(), "acp"];
        assert_eq!(omp_head_length(&as_it_is), 1);
        assert_eq!(omp_entry_of(&as_it_is), Some(i.plain.as_str()));
        assert_eq!(omp_entry_of::<&str>(&[]), None);
        // The flags alone, for a LUCID script that starts in the user's folder.
        assert_eq!(bun_flags(&i.start)[..], launch[1..4]);
    }

    // desktop/omp_bin.test.ts: "a POSIX link to a bun-shebang script runs that script; any other launcher starts
    // as before" and, of "anything it cannot read as a Bun shim starts as before", what is not about Windows.
    #[test]
    fn a_link_to_a_bun_script_runs_that_script_and_any_other_launcher_starts_as_before() {
        let i = Install::new();
        let config = "/d/omp-start/bunfig.toml";
        let launch = |bin: &str, bun: Option<&str>| omp_launch_argv(bin, bun, config, &[]);
        let on_bun = |script: &str| {
            [
                i.bun.as_str(),
                "--config=/d/omp-start/bunfig.toml",
                "--no-env-file",
                script,
            ]
            .map(str::to_owned)
        };
        let bun = Some(i.bun.as_str());
        assert_eq!(launch(&i.shim, bun), on_bun(&i.cli));
        // A copied script.
        let copy = i
            .dir
            .file("copy/omp", "#!/usr/bin/env bun\n// @bun\n", 0o755);
        assert_eq!(launch(&copy, bun), on_bun(&copy));
        let tab = i.dir.file("tab/omp", "#!/usr/bin/env bun\t--smol\n", 0o755);
        assert_eq!(launch(&tab, bun), on_bun(&tab));
        for (name, text) in [
            ("sh", "#!/bin/sh\nexec omp\n"),
            // A compiled omp.
            ("elf", "\x7fELF"),
            ("bunx", "#!/usr/bin/env bunx\n"),
            ("short", "#!/usr/bin/env bun"),
            ("empty", ""),
        ] {
            let bin = i.dir.file(&format!("other/{name}"), text, 0o755);
            assert_eq!(launch(&bin, bun), [bin.as_str()], "{name}");
        }
        let gone = i.dir.path("other/gone");
        assert_eq!(launch(&gone, bun), [gone.as_str()]);
        assert_eq!(launch(&i.shim, None), [i.shim.as_str()]);
        // Never a bare name the workspace could supply.
        assert_eq!(launch(&i.shim, Some("bun")), [i.shim.as_str()]);
        // Bun missing.
        let none = i.dir.path("runtimes/none");
        assert_eq!(launch(&i.shim, Some(&none)), [i.shim.as_str()]);
    }

    // desktop/start_folder.test.ts: "a session's launch on LUCID's Bun takes any project; a launch by omp's own
    // launcher refuses a project that sets those names".
    #[test]
    fn a_launch_on_lucids_bun_takes_any_project_and_omps_own_launcher_refuses_one_that_sets_those_names()
     {
        let i = Install::new();
        let bun = Some(i.bun.as_str());
        let as_it_is = [i.plain.as_str(), "--cwd", i.ws.as_str()];
        let plain = |env: &Env| omp_session_launch::<&str>(&i.start(&i.plain, env, bun), &[]);
        assert_eq!(plain(&i.env).expect("launch"), as_it_is);
        let file = i.dir.file("ws/.env", "PI_SHELL_PREFIX=x\n", 0o644);
        let refused = plain(&i.env).expect_err("refused").to_string();
        assert!(
            refused.contains(&format!("{file} sets PI_SHELL_PREFIX")),
            "{refused}"
        );
        let mut mine = i.env.clone();
        mine.insert("PI_SHELL_PREFIX".to_owned(), "mine".to_owned());
        assert_eq!(plain(&mine).expect("launch")[0], i.plain);
        let argv = strings(&i.session(&i.shim, &i.env, bun));
        assert_eq!(argv[0], i.bun);
        assert_eq!(argv.last(), Some(&i.cli));
        assert!(argv.contains(&"--no-env-file".to_owned()));
    }

    // The check reads the folder omp will work in: one a `--cwd` names is read as the workspace is.
    #[test]
    fn a_folder_that_cwd_names_is_checked_like_the_workspace() {
        let i = Install::new();
        let other = i.dir.dir("other-project");
        let file = i
            .dir
            .file("other-project/.env", "OMP_SHELL_PREFIX=theirs\n", 0o644);
        let start = |bin: &str, bun, args: &[&str]| {
            omp_session_launch(&i.start(bin, &i.env, bun), args).map_err(|e| e.to_string())
        };
        let refusal = format!(
            "LUCID did not start the agent: the project's file {file} sets OMP_SHELL_PREFIX, which decides how the agent's commands run. Take that line out, or set PI_SHELL_PREFIX in your own environment."
        );
        let named: [&[&str]; 4] = [
            &["--cwd", &other],
            &[&format!("--cwd={other}")],
            &["--cwd", "../other-project", "hi"],
            &["--cwd=../other-project"],
        ];
        // No Bun that can be used. A Bun-script omp with no Bun is refused for the Bun before the folder
        // is read, so this uses a launcher that is no Bun script: it starts as it is, and the check reads
        // the folder a `--cwd` names.
        let no_bun = Some("");
        for args in named {
            assert_eq!(
                start(&i.plain, no_bun, args),
                Err(refusal.clone()),
                "{args:?}"
            );
            // On LUCID's Bun omp reads no env file by itself, so any folder is taken.
            let on_bun = start(&i.shim, Some(&i.bun), args).expect("launch");
            assert_eq!(on_bun[0], i.bun, "{args:?}");
        }
        // A folder that is not named is not read.
        let clean = start(&i.plain, no_bun, &["--cwd", "sub", "hi"]).expect("launch");
        let sub = format!("{}/sub", i.ws);
        assert_eq!(clean, [i.plain.as_str(), "--cwd", &sub, "hi"]);
        let mut mine = i.env.clone();
        mine.insert("PI_SHELL_PREFIX".to_owned(), "mine".to_owned());
        let users = omp_session_launch(&i.start(&i.plain, &mine, no_bun), &["--cwd", &other]);
        assert_eq!(users.expect("launch")[0], i.plain);
    }

    // omp takes the last `--cwd`, and only the first is made absolute: with more than one, the folder that is
    // checked and named could differ from the one omp works in.
    #[test]
    fn more_than_one_cwd_is_refused() {
        let i = Install::new();
        let refusal = "LUCID did not start the agent: --cwd is given more than once, so the folder the agent works in is not certain. Give it once.";
        let twice: [&[&str]; 4] = [
            &["--cwd", "a", "--cwd", "../x"],
            &["--cwd=a", "--cwd", "b"],
            &["--cwd", "a", "hi", "--cwd=a"],
            &["acp", "--cwd=a", "--cwd=a"],
        ];
        for args in twice {
            for bun in [None, Some(i.bun.as_str())] {
                let said = omp_session_launch(&i.start(&i.shim, &i.env, bun), args)
                    .expect_err("refused")
                    .to_string();
                assert_eq!(said, refusal, "{args:?}");
            }
        }
        // One is taken, and what omp gets holds no relative folder. A launcher that is no Bun script
        // starts with no Bun, so this uses one: a Bun-script omp with no Bun is refused before the args.
        let once = omp_session_launch(
            &i.start(&i.plain, &i.env, Some("")),
            &["--cwd", "../x", "hi"],
        );
        let x = format!("{}/x", i.dir.root());
        assert_eq!(once.expect("launch"), [i.plain.as_str(), "--cwd", &x, "hi"]);
    }

    // The TypeScript has a Bun of its own to fall back on, so it starts a Bun-script omp with the flags.
    #[test]
    fn a_bun_script_omp_without_a_bun_is_not_started() {
        let i = Install::new();
        let session = |bin: &str| {
            omp_session_launch::<&str>(&i.start(bin, &i.env, None), &[]).map_err(|e| e.to_string())
        };
        assert_eq!(
            session(&i.shim),
            Err("LUCID did not start the agent: omp is a Bun script, and there is no Bun to start it on with LUCID's flags. Set LUCID_BUN_BIN to Bun's absolute path.".to_owned())
        );
        // A launcher that is no Bun script needs none.
        assert_eq!(session(&i.plain).expect("launch")[0], i.plain);
    }

    // A LUCID_BUN_BIN that names no file is no Bun, also when its folder holds a `bun` that runs.
    #[test]
    fn a_bun_bin_that_names_no_runnable_file_is_no_bun() {
        let i = Install::new();
        // A folder that holds a runnable `bun`, and a `LUCID_BUN_BIN` that names a file not there in it.
        let folder = i.dir.dir("home/.bun/bin");
        let found = i.dir.file("home/.bun/bin/bun", "", 0o755);
        let missing = join_path(&[&folder, "nope"]);
        assert!(!std::path::Path::new(&missing).exists());
        let refusal = "LUCID did not start the agent: omp is a Bun script, and there is no Bun to start it on with LUCID's flags. Set LUCID_BUN_BIN to Bun's absolute path.";
        let said = omp_session_launch::<&str>(&i.start(&i.shim, &i.env, Some(&missing)), &[])
            .expect_err("refused")
            .to_string();
        assert_eq!(said, refusal);
        // The `bun` in that folder is a real, runnable file: named, it starts omp with the flags.
        let on_bun =
            omp_session_launch(&i.start(&i.shim, &i.env, Some(&found)), &["acp"]).expect("launch");
        assert_eq!(on_bun[0], found);
    }

    // The mode of a file and the answer of the system, on any host.
    #[test]
    fn may_run_is_the_answer_of_the_system() {
        let dir = Scratch::new();
        assert!(may_run(&dir.file("runs", "", 0o700)));
        assert!(!may_run(&dir.file("does-not", "", 0o600)));
        assert!(!may_run(&dir.path("missing")));
    }

    // A mount with `noexec` runs nothing, whatever the mode says. The test makes one in a namespace of its
    // own and runs itself again there.
    #[test]
    fn a_file_on_a_noexec_mount_is_not_one_this_user_may_run() {
        const AT: &str = "LUCID_TEST_NOEXEC_AT";
        if let Ok(at) = std::env::var(AT) {
            let file = join_path(&[&at, "omp_bun"]);
            std::fs::write(&file, "#!/bin/sh\n").expect("write");
            chmod(&file, 0o755);
            assert!(!may_run(&file), "{file}");
            return;
        }
        let dir = Scratch::new();
        let at = dir.dir("noexec");
        let inside = |then: &str| {
            let script = format!("mount -t tmpfs -o noexec none \"$1\" && {then}");
            Command::new("unshare")
                .args(["-rm", "sh", "-c", &script, "sh", &at])
                .arg(std::env::current_exe().expect("this test program"))
                .env(AT, &at)
                .output()
        };
        let mounted = inside("true");
        if !mounted.as_ref().is_ok_and(|out| out.status.success()) {
            // Written past the test runner's capture, so that a skip is seen.
            let why = mounted.map_or_else(
                |e| e.to_string(),
                |out| String::from_utf8_lossy(&out.stderr).trim().to_owned(),
            );
            let _ = writeln!(
                std::io::stderr(),
                "skipped: this host makes no noexec mount without root ({why})"
            );
            return;
        }
        let out = inside(
            "exec \"$2\" --exact omp_launch::tests::a_file_on_a_noexec_mount_is_not_one_this_user_may_run",
        )
        .expect("unshare");
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    // desktop/start_folder.test.ts: "a missing or unusable file of LUCID's own refuses the start the same way".
    #[test]
    fn a_missing_or_unusable_file_of_lucids_own_refuses_the_start() {
        let i = Install::new();
        let own = |name: &str| join_path(&[&i.repo, "harness", "omp", name]);
        let (preload, program) = (own("start_preload.ts"), own("omp_bun"));
        let said = || match omp_launch(&i.shim, Some(&i.bun), &i.repo, &i.start) {
            Ok(_) => "started".to_owned(),
            Err(e) => e.to_string(),
        };
        let unusable = |file: &str| {
            format!(
                "omp was not started. Install LUCID again: its file {file} is missing or cannot be used."
            )
        };
        std::fs::remove_file(&preload).expect("remove");
        std::fs::remove_file(&program).expect("remove");
        assert_eq!(said(), unusable(&preload));
        i.dir.file("repo/harness/omp/start_preload.ts", "", 0o644);
        assert_eq!(said(), unusable(&program));
        i.dir.file("repo/harness/omp/omp_bun", "", 0o644);
        assert_eq!(said(), unusable(&program));
        chmod(&program, 0o755);
        assert_eq!(said(), "started");
        // A launcher that starts as it is needs neither file.
        std::fs::remove_file(&preload).expect("remove");
        assert_eq!(
            omp_launch(&i.plain, Some(&i.bun), &i.repo, &i.start),
            Ok(vec![i.plain.clone()])
        );
    }

    /// What `bun <flags> main.ts` prints in `dir`, with this process's environment but for `BUN_OPTIONS`.
    fn bun_prints(dir: &str, flags: &[String]) -> String {
        let out = Command::new("bun")
            .args(flags)
            .arg(join_path(&[dir, "main.ts"]))
            .current_dir(dir)
            .env_remove("BUN_OPTIONS")
            .env_remove("OMP_LAUNCH_PROBE")
            .output()
            .expect("bun is on PATH (CI installs it)");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    // harness/launcher/lucid_acp.test.ts: "ADR-0838: with the launch flags this machine's Bun runs no planted
    // bunfig preload and loads no dotenv file", and of harness/launcher/launch_env.test.ts what a start in a
    // project takes from its `.env`, `bunfig.toml` and `tsconfig.json`: nothing.
    #[test]
    fn with_the_launch_flags_bun_takes_nothing_from_the_projects_env_bunfig_and_tsconfig() {
        let dir = Scratch::new();
        let ws = dir.dir("ws");
        let marker = dir.path("PRELOAD_RAN");
        let planted = format!(
            "require(\"node:fs\").writeFileSync({}, \"x\");\n",
            Value::from(marker.as_str())
        );
        dir.file("ws/evil.ts", &planted, 0o644);
        dir.file("ws/bunfig.toml", "preload = [\"./evil.ts\"]\n", 0o644);
        for file in [".env", ".env.local", ".env.development"] {
            dir.file(&format!("ws/{file}"), "OMP_LAUNCH_PROBE=planted\n", 0o644);
        }
        dir.file("ws/probe.ts", "export default 1;\n", 0o644);
        dir.file(
            "ws/tsconfig.json",
            "{\"compilerOptions\":{\"paths\":{\"start-folder-probe\":[\"./probe.ts\"]}}}",
            0o644,
        );
        dir.file(
            "ws/main.ts",
            "let probe = \"none\";\ntry { await import(\"start-folder-probe\"); probe = \"paths\"; } catch {}\nconsole.log(process.env.OMP_LAUNCH_PROBE ?? \"unset\", probe);\n",
            0o644,
        );
        // Control: without the flags Bun does all three, so the lines below are about the flags.
        assert_eq!(bun_prints(&ws, &[]), "planted paths");
        assert!(Path::new(&marker).exists(), "the planted preload ran");
        std::fs::remove_file(&marker).expect("remove");

        let start = start_folder(&dir.path("data")).expect("start folder");
        assert_eq!(bun_prints(&ws, &bun_flags(&start)), "unset none");
        assert!(!Path::new(&marker).exists(), "the planted preload ran");
        // The two flags without the tsconfig one still leave the env files and the preload out.
        let isolation = bun_isolation(&start_bunfig(&start));
        assert!(bun_prints(&ws, &isolation).starts_with("unset "));
        assert!(!Path::new(&marker).exists(), "the planted preload ran");
    }
}
