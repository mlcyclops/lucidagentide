// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/exe_path.test.ts`.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use lucid_base::exe_path::{
    PathEnv, absolute_program, find_on_path, is_fully_qualified, powershell_exe, program_path,
    require_program, system_shell, system_tool, system32_exe,
};

const WIN: bool = cfg!(windows);

fn exe(name: &str) -> String {
    if WIN {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// node's process.platform for this host.
fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        os => os,
    }
}

fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn path_env(platform: &str, path: &str, path_ext: Option<&str>) -> PathEnv {
    PathEnv {
        platform: platform.into(),
        path: path.into(),
        path_ext: path_ext.map(Into::into),
    }
}

fn yes(_: &str, _: &str) -> bool {
    true
}

/// The TS `root` (mkdtemp + afterAll rmSync), one per test.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// ---------------------------------------------------------------------------------------------
// programPath

#[test]
fn ts_exe_path_a_copy_in_the_working_folder_or_a_relative_path_entry_is_never_chosen_an_absolute_path_entry_is()
 {
    let root = Root(std::env::temp_dir().join(format!("lucid-exe-path-{}", std::process::id())));
    let work = root.0.join("agent-worktree");
    let tools = root.0.join("tools");
    for d in [&work, &tools] {
        fs::create_dir_all(d).unwrap();
        fs::write(d.join(exe("gh")), "x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(d.join(exe("gh")), fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let tools_s = tools.to_str().unwrap().to_string();
    let prev = std::env::current_dir().unwrap();
    std::env::set_current_dir(&work).unwrap();
    let sep = if WIN { ";" } else { ":" };
    let p = host_platform();
    let r1 = program_path(
        "gh",
        &env(&[
            ("PATH", &format!(".{sep}agent-worktree")),
            ("PATHEXT", ".EXE"),
        ]),
        p,
        yes,
    );
    let r2 = program_path("gh", &env(&[("PATH", "")]), p, yes);
    let r3 = program_path(
        "gh",
        &env(&[("PATH", &format!(".{sep}{tools_s}")), ("PATHEXT", ".EXE")]),
        p,
        |c: &str, _: &str| c.to_lowercase().starts_with(&tools_s.to_lowercase()),
    );
    std::env::set_current_dir(prev).unwrap();
    assert_eq!(r1, None);
    assert_eq!(r2, None);
    assert_eq!(
        r3.map(|s| s.to_lowercase()),
        Some(tools.join(exe("gh")).to_str().unwrap().to_lowercase())
    );
}

#[test]
fn ts_exe_path_the_lookups_platform_decides_the_rules_win32_joins_with_backslash_and_honors_pathext_posix_skips_relative_entries()
 {
    let mut seen: Vec<String> = Vec::new();
    let got = find_on_path(
        "gh",
        &path_env("win32", "bin;\"C:\\tools\"", Some(".EXE;.CMD")),
        |p: &str, _: &str| {
            seen.push(p.to_string());
            p == "C:\\tools\\gh.cmd"
        },
    );
    assert_eq!(got.as_deref(), Some("C:\\tools\\gh.cmd"));
    assert_eq!(seen, ["C:\\tools\\gh.exe", "C:\\tools\\gh.cmd"]); // the relative "bin" was never probed
    assert_eq!(
        find_on_path(
            "gh",
            &path_env("linux", "::./bin:/usr/bin", None),
            |p: &str, _: &str| p == "/usr/bin/gh"
        )
        .as_deref(),
        Some("/usr/bin/gh")
    );
    // empty and relative entries = cwd
    assert_eq!(
        find_on_path("gh", &path_env("linux", "::./bin", None), yes),
        None
    );
}

#[test]
fn ts_exe_path_win32_a_drive_less_rooted_tools_or_drive_relative_c_tools_entry_is_the_working_folders_drive_so_skipped()
 {
    let mut seen: Vec<String> = Vec::new();
    let got = find_on_path(
        "gh",
        &path_env(
            "win32",
            "\\tools;C:tools;/tools;\\\\srv\\share\\bin;D:/bin",
            Some(".EXE"),
        ),
        |p: &str, _: &str| {
            seen.push(p.to_string());
            false
        },
    );
    assert_eq!(got, None);
    assert_eq!(seen, ["\\\\srv\\share\\bin\\gh.exe", "D:\\bin\\gh.exe"]);
    assert!(!is_fully_qualified("\\tools", "win32"));
    assert!(!is_fully_qualified("C:tools", "win32"));
    assert!(is_fully_qualified("C:\\tools", "win32"));
    assert!(is_fully_qualified("\\\\srv\\share", "win32"));
    assert!(!is_fully_qualified("tools", "linux"));
}

#[test]
fn ts_exe_path_a_name_that_already_has_a_pathext_extension_is_matched_as_given_a_name_with_a_folder_is_never_a_path_lookup()
 {
    assert_eq!(
        find_on_path(
            "blender.exe",
            &path_env("win32", "C:\\B", Some(".EXE;.CMD")),
            |p: &str, _: &str| p == "C:\\B\\blender.exe"
        )
        .as_deref(),
        Some("C:\\B\\blender.exe")
    );
    assert_eq!(
        absolute_program(
            "blender.exe",
            &env(&[("PATH", "C:\\B"), ("PATHEXT", ".EXE")]),
            "win32",
            |p: &str, _: &str| p == "C:\\B\\blender.exe"
        ),
        Ok("C:\\B\\blender.exe".to_string())
    );
    // .js is not runnable
    assert_eq!(
        find_on_path(
            "app.js",
            &path_env("win32", "C:\\B", Some(".EXE")),
            |p: &str, _: &str| p == "C:\\B\\app.js.exe"
        )
        .as_deref(),
        Some("C:\\B\\app.js.exe")
    );
    assert_eq!(
        find_on_path("bin\\gh", &path_env("win32", "C:\\B", Some(".EXE")), yes),
        None
    );
    assert_eq!(
        find_on_path("./gh", &path_env("linux", "/usr/bin", None), yes),
        None
    );
}

// ---------------------------------------------------------------------------------------------
// system tools

#[test]
fn ts_exe_path_by_their_system32_path_a_relative_or_missing_system_root_falls_back_to_c_windows() {
    assert_eq!(
        system32_exe("taskkill.exe", &env(&[("SystemRoot", "D:\\Win")])),
        "D:\\Win\\System32\\taskkill.exe"
    );
    assert_eq!(
        system32_exe("taskkill.exe", &env(&[("SystemRoot", "Win")])),
        "C:\\Windows\\System32\\taskkill.exe"
    );
    assert_eq!(
        system32_exe("cmd.exe", &env(&[])),
        "C:\\Windows\\System32\\cmd.exe"
    );
    // env names are case-insensitive
    assert_eq!(
        system32_exe("reg.exe", &env(&[("SYSTEMROOT", "E:\\W")])),
        "E:\\W\\System32\\reg.exe"
    );
    assert_eq!(
        powershell_exe(&env(&[("SystemRoot", "C:\\Windows")])),
        "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"
    );
    assert_eq!(
        powershell_exe(&env(&[("SystemRoot", ".")])),
        "C:\\Windows\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"
    );
    assert_eq!(
        system_tool(
            "tar",
            &env(&[("SystemRoot", "C:\\Windows")]),
            "win32",
            lucid_base::exe_path::is_executable
        ),
        Ok("C:\\Windows\\System32\\tar.exe".to_string())
    );
}

#[test]
fn ts_exe_path_the_command_interpreter_an_absolute_com_spec_naming_cmd_exe_else_system32_else_nothing()
 {
    assert_eq!(
        system_shell(Some("D:\\x\\cmd.exe"), Some("C:\\Windows")).as_deref(),
        Some("D:\\x\\cmd.exe")
    );
    // a bare ComSpec is ignored
    assert_eq!(
        system_shell(Some("cmd.exe"), Some("C:\\Windows")).as_deref(),
        Some("C:\\Windows\\System32\\cmd.exe")
    );
    assert_eq!(
        system_shell(Some("C:\\evil\\pwn.exe"), Some("C:\\Windows")).as_deref(),
        Some("C:\\Windows\\System32\\cmd.exe")
    );
    assert_eq!(system_shell(None, Some("Windows")), None);
}

#[test]
#[cfg_attr(not(windows), ignore = "Windows host only")]
fn ts_exe_path_on_this_windows_host_each_one_exists_where_we_name_it() {
    let e: HashMap<String, String> = std::env::vars().collect();
    for p in [
        system32_exe("cmd.exe", &e),
        system32_exe("taskkill.exe", &e),
        system32_exe("reg.exe", &e),
        powershell_exe(&e),
    ] {
        assert!(fs::metadata(&p).unwrap().len() > 0, "{p}");
    }
}

// ---------------------------------------------------------------------------------------------
// fail-closed

#[test]
fn ts_exe_path_nothing_on_path_is_an_error_naming_the_program_never_the_bare_name_back() {
    let is_exec = lucid_base::exe_path::is_executable;
    let e = require_program("gh", &env(&[("PATH", "")]), "linux", is_exec).unwrap_err();
    assert!(e.to_string().contains("gh is not installed"));
    let e = require_program("gh", &env(&[("PATH", ".;bin")]), "win32", yes).unwrap_err();
    assert!(e.to_string().contains("gh is not installed"));
    let e = system_tool("tar", &env(&[("PATH", "")]), "linux", is_exec).unwrap_err();
    assert!(e.to_string().contains("tar is not installed"));
    let e = absolute_program("nvidia-smi", &env(&[("PATH", "")]), "linux", is_exec).unwrap_err();
    assert!(e.to_string().contains("nvidia-smi is not installed"));
    assert_eq!(
        e.to_string(),
        "nvidia-smi is not installed (LUCID looked in the folders on PATH; it never runs a nvidia-smi from the working folder)"
    );
}

#[test]
fn ts_exe_path_an_argv0_already_absolute_is_kept_a_bare_one_is_resolved() {
    let is_exec = lucid_base::exe_path::is_executable;
    assert_eq!(
        absolute_program(
            "/opt/blender/blender",
            &env(&[("PATH", "")]),
            "linux",
            is_exec
        ),
        Ok("/opt/blender/blender".to_string())
    );
    assert_eq!(
        absolute_program(
            "C:\\B\\blender.exe",
            &env(&[("PATH", "")]),
            "win32",
            is_exec
        ),
        Ok("C:\\B\\blender.exe".to_string())
    );
    assert_eq!(
        absolute_program(
            "blender",
            &env(&[("PATH", "/opt/b")]),
            "linux",
            |p: &str, _: &str| p == "/opt/b/blender"
        ),
        Ok("/opt/b/blender".to_string())
    );
    // Not fully qualified, so never kept as given: a drive-less root and a relative path with a folder throw.
    let e = absolute_program("\\B\\blender.exe", &env(&[("PATH", "")]), "win32", yes).unwrap_err();
    assert!(e.to_string().contains("is not installed"));
    let e = absolute_program("bin/blender", &env(&[("PATH", "/opt/b")]), "linux", yes).unwrap_err();
    assert!(e.to_string().contains("is not installed"));
}
