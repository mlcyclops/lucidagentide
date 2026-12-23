// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/addon_seam.test.ts`. Like the TS, the seam reads `LUCID_ADDON_DIR` from the process
//! environment, so every test here holds `ENV_LOCK` while it changes it.
#![expect(
    clippy::unused_self,
    reason = "test double implements a trait that takes self"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test code: a panic is the assertion, fixtures are known-good"
)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use lucid_base::addon_seam::{
    ConnectorResult, addon_dir, connector_status, connector_version, run_connector,
    run_connector_reply,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());
const TIMEOUT: Duration = Duration::from_millis(60_000);

/// Holds the env lock; on drop removes `LUCID_ADDON_DIR` and every fake add-on dir (the TS afterEach).
struct Env {
    dirs: Vec<PathBuf>,
    _lock: MutexGuard<'static, ()>,
}

impl Env {
    fn lock() -> Self {
        Env {
            dirs: Vec::new(),
            _lock: ENV_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        }
    }

    fn set(&self, v: &str) {
        // SAFETY: every test in this binary that touches the environment holds ENV_LOCK.
        unsafe { std::env::set_var("LUCID_ADDON_DIR", v) };
    }

    fn unset(&self) {
        // SAFETY: as in `set`.
        unsafe { std::env::remove_var("LUCID_ADDON_DIR") };
    }

    /// The TS `fakeAddon`: <tmp>/connectors/n8n with a package.json and src/cli.ts.
    fn fake_addon(&mut self, cli_body: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let tmp = std::env::temp_dir().join(format!("lucid-addon-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let dir = tmp.join("connectors").join("n8n");
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("package.json"),
            r#"{"name":"@lucid-addon/n8n","version":"0.1.0"}"#,
        )
        .unwrap();
        fs::write(dir.join("src").join("cli.ts"), cli_body).unwrap();
        self.set(tmp.to_str().unwrap());
        self.dirs.push(tmp.clone());
        tmp
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        self.unset();
        for d in &self.dirs {
            let _ = fs::remove_dir_all(d);
        }
    }
}

#[test]
fn ts_addon_seam_without_the_add_on_status_is_installed_false_with_an_actionable_note_never_a_fake_feature()
 {
    let env = Env::lock();
    let missing = std::env::temp_dir().join("definitely-not-a-real-addon-dir");
    env.set(missing.to_str().unwrap());
    let st = connector_status("n8n");
    assert!(!st.installed);
    assert_eq!(st.dir, None);
    assert!(st.note.contains("enterprise add-on"));
    assert_eq!(connector_version("n8n"), None);
    let r = run_connector("n8n", "push", "artifact.json", TIMEOUT);
    assert!(!r.ok);
    assert!(r.detail.contains("enterprise add-on"));
}

#[test]
fn ts_addon_seam_env_lucid_addon_dir_overrides_the_sibling_default() {
    let env = Env::lock();
    env.set("X:/custom/addon");
    assert_eq!(addon_dir(), "X:/custom/addon");
    env.unset();
    assert!(addon_dir().to_lowercase().contains("lucidagentideaddon"));
}

#[test]
fn ts_addon_seam_an_installed_connector_is_dispatched_and_its_one_line_json_reply_is_returned() {
    let mut env = Env::lock();
    env.fake_addon(
        r#"console.log(JSON.stringify({ ok: true, detail: "pushed", url: "https://n8n.local/workflow/7" }));"#,
    );
    let st = connector_status("n8n");
    assert!(st.installed);
    assert_eq!(connector_version("n8n").as_deref(), Some("0.1.0"));
    let r = run_connector("n8n", "push", "artifact.json", TIMEOUT);
    assert_eq!(
        r,
        ConnectorResult {
            ok: true,
            detail: "pushed".into(),
            url: Some("https://n8n.local/workflow/7".into()),
        }
    );
}

#[test]
fn ts_addon_seam_a_connector_that_fails_or_replies_with_garbage_is_reported_as_failure_never_success()
 {
    let mut env = Env::lock();
    env.fake_addon(r#"console.error("boom"); process.exit(3);"#);
    assert!(!run_connector("n8n", "push", "artifact.json", TIMEOUT).ok);
    env.fake_addon(r#"console.log("not json at all");"#);
    let r = run_connector("n8n", "push", "artifact.json", TIMEOUT);
    assert!(!r.ok);
    assert!(r.detail.contains("not JSON"));
}

#[cfg(unix)]
#[test]
fn addon_seam_a_non_unicode_environment_variable_does_not_panic() {
    use std::os::unix::ffi::OsStrExt;
    let mut env = Env::lock();
    env.fake_addon(r"console.log(JSON.stringify({ ok: true }));");
    // SAFETY: every test in this binary that touches the environment holds ENV_LOCK.
    unsafe { std::env::set_var("LUCID_BAD_ENV", std::ffi::OsStr::from_bytes(b"\xff")) };
    let r = run_connector("n8n", "push", "artifact.json", TIMEOUT);
    // SAFETY: as above.
    unsafe { std::env::remove_var("LUCID_BAD_ENV") };
    assert!(r.ok, "{}", r.detail);
}

#[cfg(unix)]
#[test]
fn addon_seam_a_helper_holding_stdout_open_cannot_outlast_the_timeout() {
    let mut env = Env::lock();
    env.fake_addon(
        r#"Bun.spawn(["sleep", "30"], { stdout: "inherit", stderr: "inherit" }).unref();
console.log(JSON.stringify({ ok: true }));"#,
    );
    let start = std::time::Instant::now();
    let r = run_connector("n8n", "push", "artifact.json", Duration::from_secs(5));
    assert!(
        start.elapsed() < Duration::from_secs(15),
        "blocked on the helper"
    );
    assert!(r.ok, "{}", r.detail);
}

#[test]
fn addon_seam_a_connector_that_prints_past_the_cap_is_a_failure() {
    let mut env = Env::lock();
    // 9 MiB of noise before a reply that would otherwise read as success.
    env.fake_addon(
        r#"process.stdout.write("x\n".repeat(9 * 512 * 1024));
console.log(JSON.stringify({ ok: true }));"#,
    );
    let r = run_connector("n8n", "push", "artifact.json", TIMEOUT);
    assert!(!r.ok, "{}", r.detail);
    assert!(r.detail.contains("more than"), "{}", r.detail);
    let r = run_connector_reply("n8n", "push", "artifact.json", TIMEOUT);
    assert!(!r.ok && r.reply.is_none(), "{}", r.detail);
}

#[test]
fn addon_seam_a_timeout_past_the_clock_is_a_failure_not_a_panic() {
    let mut env = Env::lock();
    env.fake_addon(r"console.log(JSON.stringify({ ok: true }));");
    let r = run_connector("n8n", "push", "artifact.json", Duration::MAX);
    assert!(!r.ok, "{}", r.detail);
}
