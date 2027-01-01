// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of the engine-side tests of ADR-0846 (desktop/workspace_token_host.test.ts,
// workspace_host_decision.test.ts, workspace_clone_redirect.test.ts, saved_token_host.test.ts,
// clone_token_round3.test.ts and workspace.test.ts); PORTING.md lists the rest with the reason.
#![expect(missing_docs, reason = "test file: lints not enforced on tests")]
#![expect(clippy::unwrap_used, reason = "test helpers")]
mod common;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::{Arc, Mutex};

use common::Tmp;
use lucid_base::git_url::{
    git_label_host_env_name, git_saved_host_env_name, git_token_env_name, host_from_label,
    parse_git_remote,
};
use lucid_workspace::clone_token::*;

fn env(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|&(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

fn found(url: &str, pairs: &[(&str, &str)]) -> Option<String> {
    host_token_for_url(url, &env(pairs))
}

/// The env a saved token gives: the token, and the host it was saved for when it has one.
fn saved(host: &str, at: &str) -> BTreeMap<String, String> {
    let mut out = env(&[(&git_token_env_name(host), "tok1")]);
    if !at.is_empty() {
        out.insert(git_saved_host_env_name(host), at.to_owned());
    }
    out
}

#[test]
fn char_clone_token_a_refused_address_still_says_the_typed_token_was_not_used() {
    let why = clone_token("https://github.com/", Some("tok1"), None, &env(&[])).unwrap_err();
    assert!(
        why.starts_with("The typed token was not used: the request did not say which host"),
        "{why}"
    );
    assert!(why.contains("not a plain repository address"), "{why}");
}

#[test]
fn char_clone_token_both_the_typed_and_the_saved_token_note_are_said() {
    let stored = saved("github.com", "github.com:8443");
    let note = clone_token(
        "https://github.com/acme/widget",
        Some("tok2"),
        None,
        &stored,
    )
    .unwrap()
    .note
    .unwrap();
    assert!(note.starts_with("The typed token was not used"), "{note}");
    assert!(note.contains("is for github.com:8443"), "{note}");
}

// ── workspace_token_host.test.ts ────────────────────────────────────────────────────────────────

fn typed(url: &str, pat_host: Option<&str>) -> TypedToken {
    typed_clone_token(url, Some("tok1"), pat_host)
}

#[test]
fn ts_workspace_token_host_uses_the_typed_token_on_the_host_it_was_typed_for() {
    for (url, host) in [
        ("https://example.com/acme/widget.git", "example.com"),
        ("https://EXAMPLE.com/acme/widget.git", "Example.COM"),
        (
            "https://example.com:8443/acme/widget.git",
            "example.com:8443",
        ),
    ] {
        assert_eq!(
            typed(url, Some(host)).token.as_deref(),
            Some("tok1"),
            "{url}"
        );
    }
}

#[test]
fn ts_workspace_token_host_refuses_it_for_another_host_and_names_both() {
    let t = typed("https://example.org/acme/widget.git", Some("example.com"));
    assert_eq!(t.token, None);
    let why = t.refuse.unwrap();
    assert!(
        why.contains("example.com") && why.contains("example.org"),
        "{why}"
    );
}

#[test]
fn ts_workspace_token_host_refuses_it_for_another_port_on_the_same_name() {
    let t = typed(
        "https://example.com:8443/acme/widget.git",
        Some("example.com"),
    );
    assert!(t.token.is_none() && t.refuse.is_some());
}

#[test]
fn ts_workspace_token_host_without_the_host_it_was_typed_for_says_why() {
    let t = typed("https://example.com/acme/widget.git", None);
    assert!(t.token.is_none() && t.refuse.is_none() && t.note.is_some());
}

#[test]
fn ts_workspace_token_host_never_uses_it_for_an_ssh_address() {
    assert_eq!(
        typed("git@example.com:acme/widget.git", Some("example.com")).token,
        None
    );
}

#[test]
fn ts_workspace_token_host_a_token_typed_for_another_host_is_refused_before_anything_runs() {
    let why = clone_token(
        "https://127.0.0.1:9/acme/widget.git",
        Some("tok1"),
        Some("example.com"),
        &env(&[]),
    )
    .unwrap_err();
    assert!(why.contains("example.com"), "{why}");
}

#[test]
fn ts_workspace_token_host_scopes_the_auth_header_to_the_host_of_the_address() {
    for (url, key) in [
        (
            "https://example.com/acme/widget.git",
            "http.https://example.com/.extraHeader",
        ),
        (
            "https://example.com:8443/acme/widget.git",
            "http.https://example.com:8443/.extraHeader",
        ),
    ] {
        let (_, added) = clone_command(url, "/dst", Some(&Login::token("tok1")), &env(&[]));
        assert_eq!(added["GIT_CONFIG_KEY_0"], key);
        assert!(added["GIT_CONFIG_VALUE_0"].starts_with("Authorization: Basic "));
    }
}

/// Each request a server got, with whether it carried an `Authorization` header.
type Seen = Arc<Mutex<Vec<(String, bool)>>>;

/// A loopback http server that answers every request with `answer(path)`.
fn serve(answer: impl Fn(&str) -> String + Send + 'static) -> (u16, Seen) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let seen = Seen::default();
    let got = Arc::clone(&seen);
    std::thread::spawn(move || {
        for connection in server.incoming().take(32) {
            let mut connection = connection.unwrap();
            let mut bytes = [0; 8192];
            let n = connection.read(&mut bytes).unwrap_or(0);
            let request = String::from_utf8_lossy(&bytes[..n]).into_owned();
            let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
            let auth = request.to_ascii_lowercase().contains("\r\nauthorization:");
            got.lock().unwrap().push((path.clone(), auth));
            let _ = connection.write_all(answer(&path).as_bytes());
        }
    });
    (port, seen)
}

fn moved(to: &str) -> String {
    format!(
        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

fn gone() -> String {
    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
}

/// git's clone of `url` with [`clone_command`] and `global` as the user's settings; its stderr.
fn git_clone(t: &Tmp, url: &str, global: &str) -> String {
    t.write("gitconfig", global);
    let dest = t.path().join("dest");
    let base: BTreeMap<String, String> = [
        ("PATH", std::env::var("PATH").unwrap()),
        ("HOME", t.path().to_str().unwrap().to_owned()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_owned()),
        (
            "GIT_CONFIG_GLOBAL",
            t.path().join("gitconfig").to_str().unwrap().to_owned(),
        ),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    let (argv, added) = clone_command(
        url,
        dest.to_str().unwrap(),
        Some(&Login::token("tok1")),
        &base,
    );
    let out = Command::new("git")
        .args(argv)
        .envs(&base)
        .envs(added)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn with_auth(seen: &Seen) -> usize {
    seen.lock().unwrap().iter().filter(|(_, a)| *a).count()
}

/// The first server redirects to the second, for `url` under the first.
fn redirected(global: impl Fn(u16, u16) -> String, path: &str) -> (String, Seen, Seen) {
    let t = Tmp::new("clone-redirect");
    let (second, at_second) = serve(|_| gone());
    let (first, at_first) = serve(move |p| moved(&format!("http://127.0.0.1:{second}{p}")));
    let url = format!("http://127.0.0.1:{first}{path}");
    let said = git_clone(&t, &url, &global(first, second));
    (said, at_first, at_second)
}

#[test]
fn ts_workspace_token_host_never_sends_the_token_to_the_server_it_was_redirected_to() {
    let (said, first, second) = redirected(|_, _| String::new(), "/widget.git");
    assert!(git_saw_redirect(&said), "{said}");
    assert!(with_auth(&first) > 0);
    assert_eq!(with_auth(&second), 0);
}

// ── workspace_host_decision.test.ts ─────────────────────────────────────────────────────────────

const ROWS: [&str; 4] = [
    "https://127.0.0.1:9?q/widget",
    "https://127.0.0.1:9#f/widget",
    "https://127.0.0.1:9\\widget",
    "https://127.0.0.1:9/acme widget",
];

#[test]
fn ts_workspace_host_decision_is_not_a_remote_and_gets_no_saved_token() {
    for url in ROWS {
        assert_eq!(parse_git_remote(url), None, "{url}");
        assert_eq!(found(url, &[("LUCID_GIT_PAT_127_0_0_1", "tok1")]), None);
    }
}

#[test]
fn ts_workspace_host_decision_is_refused_before_anything_runs() {
    for url in ROWS {
        assert!(clone_token(url, None, None, &env(&[])).is_err(), "{url}");
    }
}

#[test]
fn ts_workspace_host_decision_white_space_control_or_number_only_spelling_is_not_a_remote() {
    for url in [
        "https://example.org /acme/widget",
        "https://example.org\t/acme/widget",
        "https://exa\u{1}mple.org/acme/widget",
        "https://example.org/acme /widget",
        "https://127.1/acme/widget",
    ] {
        assert_eq!(parse_git_remote(url), None, "{url}");
    }
}

#[test]
fn ts_workspace_host_decision_a_plain_address_still_parses() {
    for url in [
        "https://example.org/acme/widget.git",
        "https://example.org:8443/acme/widget?x=1#y",
    ] {
        assert_eq!(parse_git_remote(url).unwrap().host, "example.org");
    }
    assert_eq!(
        found(
            "https://127.0.0.1:9/acme/widget",
            &[("LUCID_GIT_PAT_127_0_0_1", "tok1")]
        )
        .as_deref(),
        Some("tok1")
    );
}

#[test]
fn ts_workspace_host_decision_the_redirect_decision_comes_from_gits_message() {
    for said in [
        "fatal: unable to access 'https://example.org/acme/widget/': The requested URL returned error: 301",
        "fatal: unable to update url base from redirection",
    ] {
        assert!(git_saw_redirect(said), "{said}");
    }
    for said in [
        "fatal: repository 'https://example.org/301/' not found",
        "fatal: unable to access 'https://example.org/302/': The requested URL returned error: 404",
    ] {
        assert!(!git_saw_redirect(said), "{said}");
    }
}

const WIDGET: &str = "https://example.org/acme/widget.git";

#[test]
fn ts_workspace_host_decision_carries_the_auth_header_in_the_environment_never_in_argv() {
    let (argv, added) = clone_command(WIDGET, "/dst", Some(&Login::token("tok1")), &env(&[]));
    assert_eq!(argv, ["clone", WIDGET, "/dst"]);
    let basic = "eC1hY2Nlc3MtdG9rZW46dG9rMQ==";
    let header = format!("Authorization: Basic {basic}");
    assert_eq!(
        added,
        env(&[
            ("GIT_CONFIG_COUNT", "4"),
            ("GIT_CONFIG_KEY_0", "http.https://example.org/.extraHeader"),
            ("GIT_CONFIG_VALUE_0", &header),
            ("GIT_CONFIG_KEY_1", "http.followRedirects"),
            ("GIT_CONFIG_VALUE_1", "false"),
            (
                "GIT_CONFIG_KEY_2",
                "http.https://example.org/.followRedirects"
            ),
            ("GIT_CONFIG_VALUE_2", "false"),
            (
                "GIT_CONFIG_KEY_3",
                "http.https://example.org/acme/widget.git.followRedirects"
            ),
            ("GIT_CONFIG_VALUE_3", "false"),
        ])
    );
}

#[test]
fn ts_workspace_host_decision_adds_to_config_entries_already_in_the_environment() {
    let base = env(&[
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "core.askPass"),
        ("GIT_CONFIG_VALUE_0", ""),
    ]);
    let (_, added) = clone_command(WIDGET, "/dst", Some(&Login::token("tok1")), &base);
    assert_eq!(added["GIT_CONFIG_COUNT"], "5");
    assert_eq!(
        added["GIT_CONFIG_KEY_1"],
        "http.https://example.org/.extraHeader"
    );
}

#[test]
fn ts_workspace_host_decision_without_a_token_is_a_plain_clone() {
    let (argv, added) = clone_command(WIDGET, "/dst", None, &env(&[]));
    assert_eq!((argv.len(), added.len()), (3, 0));
}

#[test]
fn ts_workspace_host_decision_ci_tokens_go_to_the_providers_public_host_only() {
    assert_eq!(
        found("https://github.com/acme/widget", &[("GITHUB_TOKEN", "ci")]).as_deref(),
        Some("ci")
    );
    for url in [
        "https://github.example.org/acme/widget",
        "https://github.com:8443/acme/widget",
    ] {
        assert_eq!(found(url, &[("GITHUB_TOKEN", "ci")]), None, "{url}");
    }
    assert_eq!(
        found(
            "https://gitlab.example.org/acme/widget",
            &[("GITLAB_TOKEN", "ci")]
        ),
        None
    );
}

#[test]
fn ts_workspace_host_decision_ci_tokens_go_to_the_host_the_ci_names() {
    let github = "https://github.example.org/acme/widget";
    for (url, token, var, value) in [
        (
            github,
            "GITHUB_TOKEN",
            "GITHUB_SERVER_URL",
            "https://github.example.org",
        ),
        (github, "GH_TOKEN", "GH_HOST", "github.example.org"),
        (
            "https://git.example.org/acme/widget",
            "GITLAB_TOKEN",
            "CI_SERVER_URL",
            "https://git.example.org",
        ),
        (
            "https://tfs.example.org/acme/_git/widget",
            "SYSTEM_ACCESSTOKEN",
            "SYSTEM_COLLECTIONURI",
            "https://tfs.example.org/acme/",
        ),
    ] {
        assert_eq!(
            found(url, &[(token, "ci"), (var, value)]).as_deref(),
            Some("ci"),
            "{url}"
        );
    }
}

#[test]
fn ts_workspace_host_decision_a_trailing_dot_is_not_a_remote() {
    assert_eq!(parse_git_remote("https://example.org./acme/widget"), None);
}

// ── workspace_clone_redirect.test.ts ────────────────────────────────────────────────────────────

#[test]
fn ts_workspace_clone_redirect_the_origin_drops_the_default_port() {
    let url = "https://example.com:443/acme/widget.git";
    let (_, added) = clone_command(url, "/dst", Some(&Login::token("tok1")), &env(&[]));
    assert_eq!(
        added["GIT_CONFIG_KEY_0"],
        "http.https://example.com/.extraHeader"
    );
    assert_eq!(
        typed(url, Some("example.com")).token.as_deref(),
        Some("tok1")
    );
}

#[test]
fn ts_workspace_clone_redirect_the_general_token_goes_to_the_public_hosts_by_exact_name_only() {
    for url in [
        "https://github.com/acme/widget",
        "https://gitlab.com/acme/widget",
        "https://dev.azure.com/acme/p/_git/widget",
    ] {
        assert!(general_token_host(url), "{url}");
    }
    for url in [
        "https://github.example.com/acme/widget",
        "https://gitlab.corp.example/acme/widget",
        "https://github.com:8443/acme/widget",
    ] {
        assert!(!general_token_host(url), "{url}");
    }
}

#[test]
fn ts_workspace_clone_redirect_the_general_token_is_not_picked_for_a_host_containing_github() {
    let general = [("LUCID_GIT_PAT", "general")];
    assert_eq!(
        found("https://github.example.com/acme/widget", &general),
        None
    );
    assert_eq!(
        found("https://github.com/acme/widget", &general).as_deref(),
        Some("general")
    );
}

#[test]
fn ts_workspace_clone_redirect_a_redirect_setting_in_the_users_config_does_not_send_the_token_on() {
    let (_, first, second) = redirected(
        |first, _| {
            format!(
                "[http \"http://127.0.0.1:{first}/away.git\"]\n\tfollowRedirects = true\n[http \"http://127.0.0.1:{first}\"]\n\tfollowRedirects = true\n"
            )
        },
        "/away.git",
    );
    assert!(with_auth(&first) > 0);
    assert_eq!(with_auth(&second), 0);
}

#[test]
fn ts_workspace_clone_redirect_a_same_host_rewrite_in_the_users_config_does_not_send_it_on() {
    let t = Tmp::new("clone-rewrite");
    let (second, at_second) = serve(|_| gone());
    let (first, at_first) = serve(move |p| {
        p.strip_prefix("/mirror/").map_or_else(gone, |rest| {
            moved(&format!("http://127.0.0.1:{second}/{rest}"))
        })
    });
    let global = format!(
        "[url \"http://127.0.0.1:{first}/mirror/\"]\n\tinsteadOf = http://127.0.0.1:{first}/\n"
    );
    git_clone(&t, &format!("http://127.0.0.1:{first}/widget.git"), &global);
    assert!(!at_first.lock().unwrap().is_empty());
    assert_eq!(with_auth(&at_second), 0);
}

/// An `ask` that answers from a table of path to `Location`.
fn table<'a>(
    moves: &'a [(&'a str, &'a str)],
) -> impl Fn(&str, &str) -> Result<Answer, String> + 'a {
    move |at: &str, auth: &str| {
        assert!(auth.starts_with("Basic "), "{auth}");
        let path = at.splitn(4, '/').nth(3).unwrap_or_default();
        let path = format!("/{}", path.split('?').next().unwrap_or_default());
        let to = moves.iter().find(|(from, _)| *from == path);
        Ok(Answer {
            status: if to.is_some() { 301 } else { 404 },
            location: to.map(|(_, to)| (*to).to_owned()),
        })
    }
}

const TOKEN: &str = "Tok1abc";

fn follow(name: &str, to: &str) -> Followed {
    let from = format!("/{name}/info/refs");
    let moves = [(from.as_str(), to)];
    follow_same_origin(
        &format!("http://127.0.0.1:1/{name}"),
        &Login::token(TOKEN),
        &table(&moves),
    )
}

fn refusal(f: Followed) -> String {
    match f {
        Followed::Refused(why) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn ts_workspace_clone_redirect_renamed_on_the_same_host_gives_the_final_address() {
    let got = follow("old.git", "/widget.git/info/refs?service=git-upload-pack");
    assert!(
        got == Followed::Moved("http://127.0.0.1:1/widget.git".to_owned()),
        "{got:?}"
    );
}

#[test]
fn ts_workspace_clone_redirect_moved_to_another_host_fails_naming_it() {
    let why = refusal(follow(
        "away.git",
        "http://example.org/widget.git/info/refs",
    ));
    assert!(why.contains("http://example.org"), "{why}");
}

#[test]
fn ts_workspace_clone_redirect_a_location_that_does_not_parse_is_an_error() {
    assert_ne!(refusal(follow("bad.git", "https://[")), "");
}

#[test]
fn ts_workspace_clone_redirect_another_host_is_named_only_without_any_form_of_the_token() {
    let why = refusal(follow(
        "away.git",
        "http://tok1abc.example.org/widget.git/info/refs",
    ));
    assert!(!why.to_lowercase().contains("tok1abc"), "{why}");
}

#[test]
fn ts_workspace_clone_redirect_a_file_address_is_named_as_such() {
    let why = refusal(follow("file.git", "file:///tmp/widget.git/info/refs"));
    assert!(why.contains("file:"), "{why}");
}

#[test]
fn ts_workspace_clone_redirect_a_final_address_holding_the_token_is_refused() {
    let why = refusal(follow("leak.git", "/x-Tok1abc/widget.git/info/refs"));
    assert!(!why.contains(TOKEN), "{why}");
}

// ── saved_token_host.test.ts ────────────────────────────────────────────────────────────────────

#[test]
fn ts_saved_token_host_is_used_on_that_host_and_port_only() {
    let other_port = saved("example.org", "example.org:8443");
    let default_port = saved("example.org", "example.org");
    let plain = "https://example.org/acme/widget";
    let ported = "https://example.org:8443/acme/widget";
    assert_eq!(
        host_token_for_url(ported, &other_port).as_deref(),
        Some("tok1")
    );
    assert_eq!(host_token_for_url(plain, &other_port), None);
    assert_eq!(
        host_token_for_url(plain, &default_port).as_deref(),
        Some("tok1")
    );
    assert_eq!(host_token_for_url(ported, &default_port), None);
}

#[test]
fn ts_saved_token_host_is_not_used_for_another_host_with_the_same_vault_name() {
    let env = saved("git.example.org", "git.example.org");
    assert_eq!(
        host_token_for_url("https://git-example.org/acme/widget", &env),
        None
    );
    assert_eq!(
        host_token_for_url("https://git.example.org/acme/widget", &env).as_deref(),
        Some("tok1")
    );
}

#[test]
fn ts_saved_token_host_with_no_host_is_not_used_where_its_vault_name_does_not_give_the_host() {
    let env = saved("git.example.org", "");
    assert_eq!(
        host_token_for_url("https://git-example.org/acme/widget", &env),
        None
    );
}

#[test]
fn ts_saved_token_host_earlier_token_is_used_only_for_the_host_its_label_names() {
    assert_eq!(
        host_from_label("Git token (git.example.org)").as_deref(),
        Some("git.example.org")
    );
    let mut env = saved("git.example.org", "");
    env.insert(
        git_label_host_env_name("git.example.org"),
        "git.example.org".to_owned(),
    );
    assert_eq!(
        host_token_for_url("https://git.example.org/acme/widget", &env).as_deref(),
        Some("tok1")
    );
    assert_eq!(
        host_token_for_url("https://git-example.org/acme/widget", &env),
        None
    );
}

#[test]
fn ts_saved_token_host_earlier_token_with_no_label_is_used_where_its_vault_name_gives_the_host() {
    assert_eq!(
        host_token_for_url(
            "https://git.example.org/acme/widget",
            &saved("git.example.org", "")
        )
        .as_deref(),
        Some("tok1")
    );
}

// ── clone_token_round3.test.ts ──────────────────────────────────────────────────────────────────

#[test]
fn ts_clone_token_round3_ssh_addresses_are_not_refused_by_the_parse_check() {
    for url in [
        "git@github-work:acme/widget.git",
        "git@gitserver:acme/widget.git",
        "git@git.example.org:/srv/widget.git",
        "ssh://git@[::1]/acme/widget.git",
    ] {
        assert_eq!(check_clone_address(url), Ok(()), "{url}");
    }
}

#[test]
fn ts_clone_token_round3_an_address_or_host_that_starts_with_a_dash_is_refused() {
    for url in [
        "git@-oProxyCommand=x:acme/widget.git",
        "-oProxyCommand=x:acme/widget.git",
        "ssh://-oProxyCommand=x/acme/widget.git",
    ] {
        assert!(check_clone_address(url).is_err(), "{url}");
    }
}

#[test]
fn ts_clone_token_round3_hosts_with_an_underscore_keep_the_host_they_were_saved_for() {
    let env = saved("git_srv.example.org", "git_srv.example.org");
    assert_eq!(
        host_token_for_url("https://git.srv.example.org/acme/widget", &env),
        None
    );
}

#[test]
fn ts_clone_token_round3_an_older_entry_with_no_host_is_not_used_for_a_host_with_an_underscore() {
    assert_eq!(
        host_token_for_url(
            "https://git_srv.example.org/acme/widget",
            &saved("git.srv.example.org", "")
        ),
        None
    );
}

#[test]
fn ts_clone_token_round3_a_label_that_names_no_host_is_not_a_host() {
    assert_eq!(host_from_label("Git token (work)").as_deref(), Some("work"));
    assert_eq!(
        host_token_for_url("https://example.org/acme/widget", &saved("example.org", "")).as_deref(),
        Some("tok1")
    );
}

#[test]
fn ts_clone_token_round3_a_clone_that_cannot_use_one_asks_to_save_the_token_again() {
    let env = saved("git.example.org", "");
    let note = saved_token_note("https://git-example.org/acme/widget", &env).unwrap();
    assert!(note.contains("Save a token for git-example.org"), "{note}");
}

#[test]
fn ts_clone_token_round3_github_ci_tokens_go_to_the_server_github_server_url_names() {
    let server = [
        ("GITHUB_TOKEN", "ci"),
        ("GITHUB_SERVER_URL", "https://github.example.org"),
    ];
    assert_eq!(
        found("https://github.example.org/acme/widget", &server).as_deref(),
        Some("ci")
    );
    assert_eq!(found("https://github.com/acme/widget", &server), None);
    let public = [
        ("GITHUB_TOKEN", "ci"),
        ("GITHUB_SERVER_URL", "https://github.com"),
    ];
    assert_eq!(
        found("https://github.com/acme/widget", &public).as_deref(),
        Some("ci")
    );
}

#[test]
fn ts_clone_token_round3_github_ci_tokens_go_to_the_server_github_server_url_names_only() {
    let server = "https://git.example.org/acme/widget";
    let other = "https://github.example.org/acme/widget";
    let public = "https://github.com/acme/widget";
    for gh_host in ["github.com", "github.example.org", "git.example.org"] {
        for name in ["GITHUB_TOKEN", "GH_TOKEN"] {
            let env = [
                (name, "ci"),
                ("GITHUB_SERVER_URL", "https://git.example.org"),
                ("GH_HOST", gh_host),
            ];
            assert_eq!(found(server, &env).as_deref(), Some("ci"), "{gh_host}");
            assert_eq!(found(public, &env), None, "{gh_host}");
            assert_eq!(found(other, &env), None, "{gh_host}");
        }
    }
    // GH_HOST alone names the host; github.com is the host when neither variable names one.
    let named = [("GITHUB_TOKEN", "ci"), ("GH_HOST", "github.example.org")];
    assert_eq!(found(other, &named).as_deref(), Some("ci"));
    assert_eq!(found(public, &named).as_deref(), Some("ci"));
    let public_server = [
        ("GITHUB_TOKEN", "ci"),
        ("GITHUB_SERVER_URL", "https://github.com"),
        ("GH_HOST", "github.example.org"),
    ];
    assert_eq!(found(public, &public_server).as_deref(), Some("ci"));
    assert_eq!(found(other, &public_server), None);
    // The other providers' variables beside them keep their own tokens apart.
    let mixed = [
        ("GITHUB_TOKEN", "ci"),
        ("GITLAB_TOKEN", "gl"),
        ("GITHUB_SERVER_URL", "https://git.example.org"),
        ("CI_SERVER_URL", "https://github.example.org"),
        ("GH_HOST", "github.example.org"),
    ];
    assert_eq!(found(server, &mixed).as_deref(), Some("ci"));
    assert_eq!(found(other, &mixed).as_deref(), Some("gl"));
}

#[test]
fn ts_clone_token_round3_a_rejected_token_names_the_git_version_that_can_send_it() {
    let said = "fatal: Authentication failed for 'https://example.org/acme/widget.git'";
    assert!(clone_error_hint(said, true, false).contains("git 2.31"));
}

// ── workspace.test.ts ───────────────────────────────────────────────────────────────────────────

const CI: [(&str, &str); 4] = [
    ("GITHUB_TOKEN", "ght"),
    ("GH_TOKEN", "gh2"),
    ("GITLAB_TOKEN", "glt"),
    ("LUCID_GITHUB_TOKEN", "lgt"),
];

#[test]
fn ts_workspace_picks_the_github_token_for_github_hosts() {
    assert_eq!(
        found("https://github.com/a/b.git", &CI).as_deref(),
        Some("ght")
    );
    assert_eq!(found("https://api.github.com/a/b.git", &CI), None);
}

#[test]
fn ts_workspace_prefers_github_token_then_gh_token_then_lucid_github_token() {
    let url = "https://github.com/a/b";
    assert_eq!(found(url, &CI[1..]).as_deref(), Some("gh2"));
    assert_eq!(found(url, &CI[3..]).as_deref(), Some("lgt"));
}

#[test]
fn ts_workspace_picks_the_gitlab_token_for_gitlab_hosts() {
    assert_eq!(
        found("https://gitlab.com/a/b.git", &CI).as_deref(),
        Some("glt")
    );
}

#[test]
fn ts_workspace_returns_none_for_ssh_addresses_and_unknown_hosts() {
    for url in [
        "git@github.com:a/b.git",
        "ssh://git@github.com/a/b.git",
        "https://example.com/a/b.git",
    ] {
        assert_eq!(found(url, &CI), None, "{url}");
    }
}

#[test]
fn ts_workspace_returns_none_when_the_token_variable_is_unset_or_blank() {
    let url = "https://github.com/a/b";
    assert_eq!(found(url, &[]), None);
    assert_eq!(found(url, &[("GITHUB_TOKEN", "  ")]), None);
}

#[test]
fn ts_workspace_the_vault_pat_is_the_fallback_after_ci_variables() {
    for url in ["https://github.com/a/b", "https://gitlab.com/a/b"] {
        assert_eq!(
            found(url, &[("LUCID_GIT_PAT", "vault")]).as_deref(),
            Some("vault")
        );
    }
    assert_eq!(
        found(
            "https://github.com/a/b",
            &[("GITHUB_TOKEN", "ci"), ("LUCID_GIT_PAT", "vault")]
        )
        .as_deref(),
        Some("ci")
    );
}

#[test]
fn ts_workspace_the_host_scoped_vault_token_wins_over_every_ci_variable() {
    let name = git_token_env_name("github.com");
    let all = [
        (name.as_str(), "scoped"),
        ("GITHUB_TOKEN", "ci"),
        ("LUCID_GIT_PAT", "vault"),
    ];
    assert_eq!(
        found("https://github.com/a/b", &all).as_deref(),
        Some("scoped")
    );
    assert_eq!(found("https://gitlab.com/a/b", &all[..1]), None);
}

#[test]
fn ts_workspace_a_self_hosted_host_gets_only_its_own_scoped_token() {
    let url = "https://git.internal.example/a/b";
    assert_eq!(found(url, &[("LUCID_GIT_PAT", "vault")]), None);
    let name = git_token_env_name("git.internal.example");
    assert_eq!(found(url, &[(&name, "mine")]).as_deref(), Some("mine"));
}

#[test]
fn ts_workspace_azure_devops_hosts_authenticate_with_a_pat() {
    let url = "https://dev.azure.com/org/proj/_git/repo";
    assert_eq!(
        found(url, &[("AZURE_DEVOPS_EXT_PAT", "az")]).as_deref(),
        Some("az")
    );
    assert_eq!(
        found(url, &[("SYSTEM_ACCESSTOKEN", "pipe")]).as_deref(),
        Some("pipe")
    );
    assert_eq!(
        found(
            "https://acme.visualstudio.com/p/_git/r",
            &[("LUCID_GIT_PAT", "vault")]
        )
        .as_deref(),
        Some("vault")
    );
    let name = git_token_env_name("dev.azure.com");
    let both = [("SYSTEM_ACCESSTOKEN", "pipe"), (name.as_str(), "saved")];
    assert_eq!(found(url, &both).as_deref(), Some("saved"));
}

#[test]
fn ts_workspace_an_inline_override_wins_over_env_and_vault_for_https() {
    let both = env(&[("GITHUB_TOKEN", "ci"), ("LUCID_GIT_PAT", "vault")]);
    let got = resolve_clone_token("https://github.com/a/b.git", Some("inline"), &both);
    assert_eq!(got.as_deref(), Some("inline"));
}

#[test]
fn ts_workspace_falls_back_to_the_env_token_without_an_override() {
    let url = "https://github.com/a/b.git";
    let vault = env(&[("LUCID_GIT_PAT", "vault")]);
    assert_eq!(
        resolve_clone_token(url, Some(""), &vault).as_deref(),
        Some("vault")
    );
    let ci = env(&[("GITHUB_TOKEN", "ci")]);
    assert_eq!(resolve_clone_token(url, None, &ci).as_deref(), Some("ci"));
}

#[test]
fn ts_workspace_ignores_an_override_on_a_non_https_address() {
    assert_eq!(
        resolve_clone_token("git@github.com:a/b.git", Some("inline"), &env(&[])),
        None
    );
}

#[test]
fn ts_workspace_auth_failure_with_no_token_names_the_token_to_paste() {
    let hint = clone_error_hint(
        "fatal: Authentication failed for 'https://github.com/x/y.git'",
        false,
        false,
    )
    .to_lowercase();
    assert!(hint.contains("private repo") && hint.contains("personal access token"));
}

#[test]
fn ts_workspace_auth_failure_with_a_token_says_it_was_rejected() {
    assert!(clone_error_hint("remote: Repository not found", true, false).contains("rejected"));
}

#[test]
fn ts_workspace_an_ssh_failure_points_at_keys_never_at_a_token() {
    for said in [
        "git@github.com: Permission denied (publickey).",
        "Host key verification failed.",
        "Permission denied, please try again. (batch mode)",
    ] {
        let hint = clone_error_hint(said, false, true).to_lowercase();
        assert!(hint.contains("ssh"), "{hint}");
        assert!(!hint.contains("personal access token for"), "{hint}");
    }
}

#[test]
fn ts_workspace_a_non_auth_error_passes_through() {
    let said = "fatal: unable to access: could not resolve host";
    assert!(clone_error_hint(said, false, false).contains("could not resolve host"));
    assert_eq!(clone_error_hint("", false, false), "git clone failed");
}

#[test]
fn char_clone_token_redact_takes_every_spelling_and_debug_prints_no_token() {
    let token = "Ab/c+d";
    let text = "ab/C+D Ab%2Fc%2Bd 41622f632b64 eC1hY2Nlc3MtdG9rZW46QWIvYytk QWIvYytk";
    assert_eq!(
        redact(text, Some(&Login::token(token))),
        "*** *** *** *** ***"
    );
    let decided = clone_token(
        "https://example.org/a/b",
        Some("s3cret"),
        Some("example.org"),
        &env(&[]),
    )
    .unwrap();
    assert_eq!(decided.login, Some(Login::token("s3cret")));
    assert!(
        !format!(
            "{decided:?} {:?}",
            typed_clone_token(
                "https://example.org/a/b",
                Some("s3cret"),
                Some("example.org")
            )
        )
        .contains("s3cret")
    );
}

#[test]
fn char_clone_token_a_login_from_the_address_is_sent_as_given() {
    let sent = |url: &str, typed: Option<&str>| {
        let decided = clone_token(url, typed, Some("github.com"), &env(&[])).unwrap();
        let (_, added) = clone_command(url, "/dst", decided.login.as_ref(), &env(&[]));
        added.get("GIT_CONFIG_VALUE_0").cloned()
    };
    // "deploy-1:made@up"
    assert_eq!(
        sent("https://deploy-1:made%40up@github.com/a/b", None).as_deref(),
        Some("Authorization: Basic ZGVwbG95LTE6bWFkZUB1cA==")
    );
    // A typed token wins: "x-access-token:tok1".
    assert_eq!(
        sent("https://deploy-1:made-up@github.com/a/b", Some("tok1")).as_deref(),
        Some("Authorization: Basic eC1hY2Nlc3MtdG9rZW46dG9rMQ==")
    );
    assert_eq!(sent("http://deploy-1:made-up@github.com/a/b", None), None);
    assert_eq!(sent("https://org-name@github.com/a/b", None), None);
    let login = clone_token(
        "https://deploy-1:made-up@github.com/a/b",
        None,
        None,
        &env(&[]),
    )
    .unwrap()
    .login;
    let said = "made-up bWFkZS11cA== ZGVwbG95LTE6bWFkZS11cA==";
    assert_eq!(redact(said, login.as_ref()), "*** *** ***");
    assert!(!format!("{login:?}").contains("made"));
}

#[test]
fn char_clone_token_another_port_is_another_repository() {
    let origin = "https://git.invalid/alice/tools.git";
    for same in [
        "https://git.invalid:443/alice/tools",
        "http://git.invalid/alice/tools",
        "ssh://git@git.invalid:2222/alice/tools",
    ] {
        assert!(same_repository(origin, same), "{same}");
    }
    assert!(!same_repository(
        origin,
        "https://git.invalid:8443/alice/tools.git"
    ));
}

#[test]
fn char_clone_token_only_folders_of_killed_clones_of_this_name_are_named() {
    let root = Tmp::new("clone-leftovers");
    let dest = root.path().join("tools");
    assert_eq!(leftovers_note(&dest), None);
    for name in [
        ".tools.clone-ba9876543210",
        ".tools.clone-0123456789ab",
        ".other.clone-0123456789ab",
        ".tools.clone-notes",
        "tools",
    ] {
        std::fs::create_dir(root.path().join(name)).unwrap();
    }
    assert_eq!(
        leftovers_note(&dest).unwrap(),
        format!(
            "clone: folders of an unfinished clone, not deleted, in {}: .tools.clone-0123456789ab, .tools.clone-ba9876543210",
            root.path().display()
        )
    );
}

#[test]
fn char_clone_token_no_token_of_any_source_goes_over_plain_http() {
    let url = "http://github.com/acme/widget.git";
    let mut env = env(&[("GITHUB_TOKEN", "ghp_1"), ("LUCID_GIT_PAT", "tok-2")]);
    env.insert(git_token_env_name("github.com"), "saved-0".to_owned());
    assert_eq!(host_token_for_url(url, &env), None);
    assert_eq!(resolve_clone_token(url, Some("typed-3"), &env), None);
    let typed = typed_clone_token(url, Some("typed-3"), Some("github.com"));
    assert_eq!((typed.token, typed.refuse, typed.note), (None, None, None));
}

#[test]
fn char_clone_token_a_backslash_anywhere_is_not_a_remote() {
    for url in [
        r"https://github.com/acme\widget",
        r"git@github.com:acme\widget",
        r"ssh://git@github.com/acme\widget",
    ] {
        assert_eq!(parse_git_remote(url), None, "{url}");
    }
}
