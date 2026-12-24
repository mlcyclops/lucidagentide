// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Reading a policy and the type of every setting (ADR-0844): port of `desktop/policy_settings.test.ts` and of the
//! tests beside the shared cases in `desktop/policy_file.test.ts`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use lucid_attach::attach_kinds::ATTACH_LIMITS;
use lucid_policy::egress_policy::{EgressStore, EgressVerdict, clamp_egress, egress_verdict};
use lucid_policy::exec_policy::{
    ExecOpts, ExecStore, ExecVerdict, clamp_exec, classify_command, denies, exec_verdict,
};
use lucid_policy::json::Value;
use lucid_policy::managed_config::*;

const CAP: u64 = 64 << 20;
#[cfg(unix)]
const OWNERS: &str = include_str!("../../../fixtures/policy_cases/machine_file_owner.json");

/// A temp folder removed on drop.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lucid-policy-file-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
    fn file(&self, name: &str, body: &str) -> PathBuf {
        let p = self.0.join(name);
        std::fs::write(&p, body).expect("write policy");
        chmod(&p, 0o644);
        p
    }
    fn policy(&self, machine: &str, registry: Option<&[&str]>) -> Policy {
        load_policy_with(
            &PolicySources {
                machine: self.file("machine.json", machine),
                variable: None,
                registry: registry.map_or(GroupPolicy::Absent, |r| GroupPolicy::Text(reg(r))),
            },
            &|_, _| None,
        )
        .policy
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn chmod(p: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

#[cfg(not(unix))]
fn chmod(_: &Path, _: u32) {}

fn reg(lines: &[&str]) -> String {
    let mut out = "k".to_owned();
    for l in lines {
        out.push_str("\r\n    ");
        out.push_str(l);
    }
    out
}

fn mc(json: &str) -> ManagedConfig {
    ManagedConfig::parse(json).expect("a policy")
}

fn managed(policy: Policy) -> ManagedConfig {
    match policy {
        Policy::Managed(c) => c,
        other => panic!("{other:?}"),
    }
}

/// The policy of Group Policy text alone.
fn group(text: &str) -> LoadedPolicy {
    load_policy_with(
        &PolicySources {
            machine: "/lucid-no-such-folder/none.json".into(),
            variable: None,
            registry: GroupPolicy::Text(text.to_owned()),
        },
        &|_, _| None,
    )
}

fn machine_alone(path: &Path) -> LoadedPolicy {
    load_policy_with(
        &PolicySources {
            machine: path.to_path_buf(),
            variable: None,
            registry: GroupPolicy::Absent,
        },
        &|_, _| None,
    )
}

fn reason(policy: Policy) -> String {
    match policy {
        Policy::Unusable { reason, .. } => reason,
        other => panic!("{other:?}"),
    }
}

/// Every setting that has a strictest value.
fn leaves(v: &Value, at: &[String], out: &mut Vec<(Vec<String>, Value)>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                leaves(v, &[at, std::slice::from_ref(k)].concat(), out);
            }
        }
        v => out.push((at.to_vec(), v.clone())),
    }
}

fn nest(path: &[String], v: &str) -> String {
    path.iter()
        .rfold(v.to_owned(), |inner, k| format!("{{\"{k}\":{inner}}}"))
}

#[test]
fn every_setting_has_its_type_or_its_strictest_value() {
    let mut all = Vec::new();
    leaves(&Value::from(strictest_policy().clone()), &[], &mut all);
    assert!(all.len() > 40, "{}", all.len());
    for (path, strict) in all {
        let at: Vec<&str> = path.iter().map(String::as_str).collect();
        let get = |json: String| mc(&json).get(&at).cloned();
        let want = Some(strict);
        assert_eq!(get(nest(&path, r#"{"wrong":"type"}"#)), want, "{at:?}");
        assert_eq!(get(nest(&path, "null")), None, "{at:?}: null means absent");
        if let Some((_, section @ [_, ..])) = path.split_last() {
            let whole = get(nest(section, "\"wrong type\""));
            assert_eq!(whole, want, "{at:?}: the section has the wrong type");
        }
    }
}

#[test]
fn text_settings_that_restrict_nothing_are_dropped_when_they_are_not_text() {
    let c = mc(
        r#"{"orgName":7,"updateFeedUrl":[],"logging":{"endpoint":1,"format":"xml"},"skillRegistry":{"localRoot":{}},"browserRelayExtensionDir":true}"#,
    );
    assert_eq!(c, mc(r#"{"logging":{},"skillRegistry":{}}"#));
    assert_eq!(c.org_name(), None);
}

#[test]
fn settings_of_the_right_type_and_unknown_keys_stay_as_written() {
    let json = r#"{"orgName":"Example Corp","future":{"a":[1,null]},"security":{"exec":{"denylist":[],"lock":false}},"jobs":{"maxArmed":2},"workspaceRoots":["/srv/work"]}"#;
    assert_eq!(Value::from(mc(json)), Value::parse(json).expect("JSON"));
    let unknown = mc(r#"{"security":{"other":null}}"#);
    assert_eq!(unknown.get(&["security", "other"]), Some(&Value::Null));
}

#[test]
fn a_deny_list_that_cannot_be_read_leaves_nothing_allowed() {
    let t = Temp::new();
    let asks = |c: &ManagedConfig| {
        let store = EgressStore {
            allow_hosts: vec!["docs.example.com".into()],
            ..EgressStore::default()
        };
        let store = clamp_egress(&store, c.egress_policy().as_ref());
        egress_verdict(&store, "https://docs.example.com/") == EgressVerdict::Prompt
    };
    let c = managed(t.policy(
        r#"{"models":{"allowed":["example"],"denied":"example/x"},"security":{"egress":{"allowedHosts":["docs.example.com"],"deniedHosts":7}}}"#,
        None,
    ));
    assert!(!model_allowed("example/some-model", Some(&c)));
    assert!(asks(&c));
    let good = r#"{"security":{"egress":{"allowedHosts":["docs.example.com"]}}}"#;
    assert!(!asks(&mc(good)));
    let c = managed(t.policy(good, Some(&["EgressDeniedHosts    REG_DWORD    0x1"])));
    assert!(asks(&c));
}

#[test]
fn a_null_in_the_machine_file_leaves_the_group_policy_value_in_place() {
    let c = managed(Temp::new().policy(
        r#"{"security":{"exec":{"requireIsolation":null}}}"#,
        Some(&["ExecRequireIsolation    REG_DWORD    0x1"]),
    ));
    assert!(managed_require_isolation(Some(&c)));
}

#[test]
fn entries_of_empty_text_do_not_count_and_a_list_with_nothing_else_has_the_wrong_type() {
    let c = mc(
        r#"{"models":{"allowed":[""," "],"denied":[" ","example/x"]},"workspaceRoots":[""],"security":{"exec":{"denylist":[]},"egress":{"allowedHosts":[" "]}}}"#,
    );
    let strict = strictest_policy();
    for path in [
        &["models", "allowed"][..],
        &["workspaceRoots"],
        &["security", "egress", "allowedHosts"],
    ] {
        assert_eq!(c.get(path), strict.get(path), "{path:?}");
    }
    let list = |path: &[&str]| PolicyList::from_value(c.get(path));
    let denied = PolicyList::Strings(vec!["example/x".into()]);
    assert_eq!(list(&["models", "denied"]), denied);
    let none = PolicyList::Strings(Vec::new());
    assert_eq!(list(&["security", "exec", "denylist"]), none);
}

#[test]
fn the_denylist_entry_star_stands_for_every_program() {
    let clamp = |store: &ExecStore, denylist: &str| {
        let c = mc(&format!(
            r#"{{"security":{{"exec":{{"denylist":{denylist}}}}}}}"#
        ));
        clamp_exec(store, c.exec_policy().as_ref())
    };
    let user = ExecStore {
        danger_mode: true,
        allow_programs: vec!["ls".into()],
        ..ExecStore::default()
    };
    let turn = ExecOpts {
        turn_allowed: true,
        unattended: false,
    };
    let alone = ExecOpts {
        turn_allowed: false,
        unattended: true,
    };
    for denylist in [r#"["*"]"#, r#""npm""#, "7", "{}", "true", r#"["npm",7]"#] {
        let store = clamp(&user, denylist);
        for cmd in ["ls", "git status", "npm install", "cd a && make b"] {
            let cls = classify_command(cmd);
            assert_eq!(
                exec_verdict(&store, &cls, turn),
                ExecVerdict::Prompt,
                "{cmd}"
            );
            assert_eq!(
                exec_verdict(&store, &cls, alone),
                ExecVerdict::Block,
                "{cmd}"
            );
            assert!(denies(&store, cls.key.as_deref()), "{cmd}");
        }
    }
    let named = clamp(&ExecStore::default(), r#"["npm"]"#);
    assert!(denies(&named, Some("npm")));
    assert!(!denies(&named, None));
    let ls = exec_verdict(&named, &classify_command("ls"), ExecOpts::default());
    assert_eq!(ls, ExecVerdict::Allow);
}

#[test]
fn the_machine_file_wins_per_setting_in_every_section() {
    let c = managed(Temp::new().policy(
        r#"{"attribution":{"allowSkip":true},"jobs":{"lock":true},"skillRegistry":{"localRoot":"/srv/skills"},"fleet":{"maxLanes":null}}"#,
        Some(&[r#"Json    REG_SZ    {"attribution":{"requireEmail":true,"allowSkip":false},"jobs":{"enabled":false},"skillRegistry":{"enabled":false},"fleet":{"maxLanes":2}}"#]),
    ));
    assert_eq!(
        c,
        mc(
            r#"{"attribution":{"requireEmail":true,"allowSkip":true},"jobs":{"enabled":false,"lock":true},"skillRegistry":{"enabled":false,"localRoot":"/srv/skills"},"fleet":{"maxLanes":2}}"#
        )
    );
}

#[test]
fn an_mcp_list_without_a_usable_entry_is_still_the_organizations_list() {
    assert!(managed_mcp_listed(Some(&mc(r#"{"mcpCatalog":"x"}"#))));
    assert!(!managed_mcp_listed(Some(&mc(r#"{"mcpCatalog":[]}"#))));
    assert!(!managed_mcp_listed(None));
}

// ---- flat Group Policy values -------------------------------------------------------------------

#[test]
fn a_flat_value_reads_as_its_setting_needs_or_strictest() {
    let cases: &[(&[&str], &str)] = &[
        (
            &[
                "ExecDisableDangerMode    REG_SZ    yes",
                "CollabAllowServe    REG_SZ    false",
                "ExecDenylist    REG_DWORD    0x1",
                "AttachmentsMaxFiles    REG_SZ    many",
                "UpdateChannel    REG_SZ    nightly",
                "WorkspaceRoots    REG_BINARY    00",
            ],
            r#"{"updateChannel":"managed","workspaceRoots":["/lucid-policy-unusable"],"security":{"exec":{"disableDangerMode":true,"denylist":["*"]},"attachments":{"maxFiles":1}},"collab":{"allowServe":false}}"#,
        ),
        (
            &[
                "execdenylist    REG_SZ    npm",
                "ORGNAME    REG_SZ    Example Corp",
                "ExecLock    REG_SZ    ",
                "ExecMaxAutoTier    REG_SZ    ",
            ],
            r#"{"orgName":"Example Corp","security":{"exec":{"denylist":["npm"]}}}"#,
        ),
        (
            &[r#"json    REG_SZ    {"asksageOnly":true}"#],
            r#"{"asksageOnly":true}"#,
        ),
        (
            &[
                "OrgName    REG_BINARY    0102",
                "ExecLock    REG_DWORD    0x1",
            ],
            r#"{"security":{"exec":{"lock":true}}}"#,
        ),
        (
            &[
                "ModelsAllowed    REG_SZ    ,",
                "ExecDenylist    REG_BINARY    ",
            ],
            r#"{"security":{"exec":{"denylist":["*"]}},"models":{"allowed":["policy-unreadable.invalid"]}}"#,
        ),
        (
            &[
                "ExecRequireIsolation    REG_BINARY    00",
                "CollabAllowServe    REG_NONE    01",
            ],
            r#"{"security":{"exec":{"requireIsolation":true}},"collab":{"allowServe":false}}"#,
        ),
        (
            &[
                "ExecRequireIsolation    REG_QWORD    0x0",
                "CollabAllowServe    REG_EXPAND_SZ    1",
            ],
            r#"{"security":{"exec":{"requireIsolation":false}},"collab":{"allowServe":true}}"#,
        ),
    ];
    for (lines, want) in cases {
        assert_eq!(
            parse_registry_policy(&reg(lines)),
            Some(mc(want)),
            "{lines:?}"
        );
    }
    for (value, on) in [
        ("1", true),
        ("0", false),
        ("0x1", true),
        ("0x0", false),
        ("00", false),
        ("10", true),
        ("f", false),
        ("fa", false),
        ("yes", false),
    ] {
        let line = format!("CollabAllowServe    REG_SZ    {value}");
        let c = parse_registry_policy(&reg(&[&line]));
        assert_eq!(collab_serve_allowed(c.as_ref()), on, "{value}");
    }
}

#[test]
fn a_value_with_a_line_break_has_the_wrong_type() {
    let deny = |v: &str| {
        mc(&format!(
            r#"{{"security":{{"exec":{{"denylist":["{v}"]}}}}}}"#
        ))
    };
    for br in ["\n", "\r\n", "\r", "\r\r\n", "\u{2028}", "\u{2029}"] {
        let one = |value: String| group(&reg(&[&value])).policy;
        let list = |v: &str| managed(one(format!("ExecDenylist    REG_SZ    {v}")));
        assert_eq!(list(&format!("npm{br}curl")), deny("*"), "{br:?}");
        assert_eq!(list(&format!("{br}npm")), deny("*"), "{br:?}");
        assert_eq!(list(&format!("npm{br}")), deny("npm"), "{br:?}");
        let json = |v: String| one(format!("Json    REG_SZ    {v}"));
        assert_eq!(
            reason(json(format!(r#"{{{br}"asksageOnly":true}}"#))),
            "it holds a line break"
        );
        assert_eq!(
            managed(json(format!(r#"{{"asksageOnly":true}}{br}"#))),
            mc(r#"{"asksageOnly":true}"#)
        );
    }
    let text = "HKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\r\n    ExecDenylist    REG_SZ    npm\r\n\r\nHKEY_LOCAL_MACHINE\\Software\\Policies\\LucidAgentIDE\\Sub\r\n    X    REG_SZ    y\r\nLUCID-POLICY present";
    assert_eq!(parse_registry_policy(text), Some(deny("npm")));
}

#[test]
fn a_json_value_that_is_there_and_empty_cannot_be_used_and_an_empty_object_is_a_policy() {
    let key = PathBuf::from(format!(r"{GPO_KEY}\Json"));
    for json in [
        "Json    REG_SZ    \r\n{\"asksageOnly\":true}",
        "Json    REG_SZ    ",
        "JSON    REG_SZ",
    ] {
        let loaded = group(&reg(&[json]));
        assert_eq!(loaded.path.as_ref(), Some(&key), "{json:?}");
        assert!(matches!(loaded.policy, Policy::Unusable { .. }), "{json:?}");
        assert_eq!(loaded.fips_by, ["Group Policy, which cannot be read"]);
    }
    let t = Temp::new();
    let variable = t.file("variable.json", r#"{"orgName":"User File"}"#);
    let loaded = load_policy_with(
        &PolicySources {
            machine: t.0.join("none.json"),
            variable: Some(variable.clone()),
            registry: GroupPolicy::Text(reg(&["Json    REG_SZ    {}"])),
        },
        &|_, _| None,
    );
    assert_eq!(loaded.policy, Policy::Managed(mc("{}")));
    assert_eq!(loaded.ignored_variable, Some(variable));
}

// ---- reading ------------------------------------------------------------------------------------

#[test]
fn five_hundred_and_twelve_levels_are_read_and_brackets_inside_text_are_not_levels() {
    let nested = |levels: usize| {
        let (open, close) = ("[".repeat(levels - 1), "]".repeat(levels - 1));
        format!("{{\"a\":{open}{close}}}")
    };
    assert!(ManagedConfig::parse(&nested(512)).is_some(), "512 levels");
    assert!(ManagedConfig::parse(&nested(513)).is_none(), "513 levels");
    let name = format!(r#"\\\" {}"#, "[{".repeat(600));
    let c = mc(&format!(r#"{{"orgName":"{name}"}}"#));
    assert!(c.org_name().is_some_and(|n| n.ends_with("[{")), "{c:?}");
}

#[test]
fn the_reason_a_policy_cannot_be_used_is_named() {
    let t = Temp::new();
    for (body, want) in [
        ("{ no", "it is not valid JSON"),
        ("[1]", "it is not a JSON object"),
        (" ", "it is empty"),
        (&*"[".repeat(600), "it is nested more than 512 levels deep"),
    ] {
        assert_eq!(reason(t.policy(body, None)), want);
    }
    let none = load_policy_with(
        &PolicySources {
            machine: t.0.join("none.json"),
            variable: None,
            registry: GroupPolicy::Unusable,
        },
        &|_, _| None,
    );
    assert!(reason(none.policy).contains("Group Policy"));
}

/// The file is one byte over or exactly at the cap; a hole costs no disk space, and a blank is no JSON inside one.
#[test]
fn a_policy_file_of_exactly_the_cap_is_read() {
    let t = Temp::new();
    let mut body = br#"{"orgName":"Example Corp"}"#.to_vec();
    body.resize(usize::try_from(CAP).expect("fits"), b' ');
    let p = t.file("machine.json", "");
    std::fs::write(&p, &body).expect("write");
    let c = managed(machine_alone(&p).policy);
    assert_eq!(c.org_name(), Some("Example Corp"));
    body.push(b' ');
    std::fs::write(&p, &body).expect("write");
    assert_eq!(reason(machine_alone(&p).policy), "it is larger than 64 MiB");
}

#[test]
fn a_variable_that_names_no_file_or_the_machine_file_is_not_reported() {
    let t = Temp::new();
    let load = |machine: &Path, variable: PathBuf| {
        load_policy_with(
            &PolicySources {
                machine: machine.to_path_buf(),
                variable: Some(variable),
                registry: GroupPolicy::Absent,
            },
            &|_, _| None,
        )
    };
    let none = t.0.join("none.json");
    let plain = t.file("file", "x");
    for missing in [t.0.join("missing.json"), plain.join("below.json")] {
        let loaded = load(&none, missing);
        assert_eq!((loaded.policy, loaded.path), (Policy::Unmanaged, None));
    }
    let machine = t.file("machine.json", r#"{"orgName":"Example Corp"}"#);
    let folder = t.0.file_name().expect("a name");
    for same in [
        machine.clone(),
        t.0.join("missing.json"),
        t.0.join(".").join("machine.json"),
        t.0.join("..").join(folder).join("machine.json"),
    ] {
        let loaded = load(&machine, same);
        assert_eq!(loaded.ignored_variable, None);
        assert_eq!(loaded.path.as_ref(), Some(&machine));
    }
}

#[cfg(unix)]
#[test]
fn a_path_that_is_no_plain_trusted_file_is_present_and_cannot_be_used() {
    use std::os::unix::fs::symlink;

    let t = Temp::new();
    let why = |p: &Path| reason(machine_alone(p).policy);
    let file = t.file("group.json", "{}");
    for mode in [0o664, 0o646] {
        chmod(&file, mode);
        assert_eq!(why(&file), "group or others can write to it");
    }
    assert_eq!(why(&t.0), "it is not a regular file");
    let fifo = t.0.join("fifo.json");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.is_ok_and(|s| s.success()), "mkfifo");
    chmod(&fifo, 0o644);
    assert_eq!(why(&fifo), "it is not a regular file");
    let itself = t.0.join("itself.json");
    symlink(&itself, &itself).expect("link");
    assert!(why(&itself).starts_with("it cannot be opened"));

    let link = t.0.join("link.json");
    symlink(t.0.join("missing.json"), &link).expect("link");
    assert_eq!(why(&link), "it is a link to a missing file");
    let folder = t.0.join("folder");
    symlink(t.0.join("missing"), &folder).expect("link");
    assert_eq!(
        why(&folder.join("p.json")),
        "it is a link to a missing file"
    );
    let variable = load_policy_with(
        &PolicySources {
            machine: t.0.join("none.json"),
            variable: Some(link),
            registry: GroupPolicy::Absent,
        },
        &|_, _| None,
    );
    assert_eq!(variable.policy, Policy::Unmanaged);

    // Root may open and search everything.
    chmod(&file, 0o000);
    if std::fs::File::open(&file).is_err() {
        assert_eq!(why(&file), "LUCID has no permission to read it");
        let closed = t.0.join("closed");
        std::fs::create_dir(&closed).expect("folder");
        let inside = t.file("closed/p.json", "{}");
        chmod(&closed, 0o000);
        let got = why(&inside);
        chmod(&closed, 0o755);
        assert_eq!(got, "LUCID has no permission to read it");
    }
}

/// Who owns the machine file and the folders on the way to it, as data: each path is what the file system says there.
#[cfg(unix)]
#[test]
fn every_machine_file_owner_case() {
    let cases = Value::parse(OWNERS).expect("the case file parses");
    let cases = cases.as_array().expect("a list").iter();
    let cases: Vec<&Value> = cases.filter(|c| c.get("system").is_none()).collect();
    assert!(cases.len() > 20, "{}", cases.len());
    let mut failed = Vec::new();
    for case in cases {
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
        let entries = case.get("entries").expect("entries");
        let look = |path: &Path| {
            let entry = entries.get(path.to_str().expect("UTF-8"));
            let entry = entry.ok_or(std::io::ErrorKind::PermissionDenied)?;
            let owner = entry
                .get("owner")
                .and_then(Value::as_f64)
                .expect("an owner");
            let mode = text(entry, "mode").expect("a mode");
            Ok(FileFacts {
                owner: owner.to_string().parse().expect("a user id"),
                mode: u32::from_str_radix(&mode, 8).expect("octal"),
                link: text(entry, "link").map(PathBuf::from),
            })
        };
        let path = text(case, "path").expect("a path");
        let problem = owner_problem(Path::new(&path), &look);
        let used = text(case, "expect").as_deref() == Some("used");
        if problem.is_none() != used {
            failed.push(format!("{:?}: {problem:?}", text(case, "id")));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// The check runs on real files: one of this user is no administrator's file, and the variable's file needs no check.
#[cfg(unix)]
#[test]
fn a_machine_file_of_an_ordinary_user_cannot_be_used() {
    use std::os::unix::fs::MetadataExt;

    let t = Temp::new();
    let file = t.file("p.json", r#"{"orgName":"Example Corp"}"#);
    if std::fs::metadata(&file).expect("metadata").uid() == 0 {
        return; // root is the administrator
    }
    let load = |machine: &Path, variable: Option<PathBuf>| {
        load_policy(&PolicySources {
            machine: machine.to_path_buf(),
            variable,
            registry: GroupPolicy::Absent,
        })
    };
    let loaded = load(&file, None);
    assert_eq!(loaded.path.as_ref(), Some(&file));
    assert_eq!(loaded.policy.config(), Some(strictest_policy()));
    assert_ne!(reason(loaded.policy), "");
    let loaded = load(&t.0.join("none.json"), Some(file));
    assert_eq!(managed(loaded.policy).org_name(), Some("Example Corp"));
}

#[test]
fn a_machine_file_that_does_not_pass_the_check_leaves_the_strictest_settings() {
    let t = Temp::new();
    let sources = PolicySources {
        machine: t.file("machine.json", r#"{"asksageOnly":false}"#),
        variable: None,
        registry: GroupPolicy::Text(reg(&["ExecDenylist    REG_SZ    npm"])),
    };
    let loaded = load_policy_with(&sources, &|_, _| Some("others can write to it".to_owned()));
    assert_eq!(loaded.policy.config(), Some(strictest_policy()));
    assert_eq!(reason(loaded.policy), "others can write to it");
    let passed = managed(load_policy_with(&sources, &|_, _| None).policy);
    assert!(!managed_asksage_only(Some(&passed)));
    assert!(passed.exec_policy().is_some());
}

#[test]
fn values_below_a_subkey_are_not_the_policy() {
    const KEY: &str = r"HKEY_LOCAL_MACHINE\SOFTWARE\Policies\LucidAgentIDE";
    let own = "    ExecDenylist    REG_SZ    npm,curl\r\n    ExecDisableDangerMode    REG_DWORD    0x1\r\n";
    let below = "    ExecDenylist    REG_SZ    \r\n    ExecDisableDangerMode    REG_DWORD    0x0\r\n    Json    REG_SZ    { bad\r\n";
    let want = managed(group(&format!("\r\n{KEY}\r\n{own}")).policy);
    assert!(want.exec_policy().is_some_and(|e| e.disable_danger_mode));
    for text in [
        format!("\r\n{KEY}\r\n{own}\r\n{KEY}\\Old\r\n{below}"),
        format!("\r\n{KEY}\\Old\r\n{below}\r\n{KEY}\r\n{own}"),
    ] {
        assert_eq!(managed(group(&text).policy), want, "{text}");
    }
    let only_below = format!("\r\n{KEY}\r\n\r\n{KEY}\\Old\r\n{below}");
    assert_eq!(group(&only_below).policy, Policy::Unmanaged);
}

#[test]
fn a_line_under_the_key_that_cannot_be_read_makes_group_policy_unusable() {
    const KEY: &str = r"HKEY_LOCAL_MACHINE\Software\Policies\LucidAgentIDE";
    let good = "    ExecDenylist    REG_SZ    npm";
    for bad in [
        "\tExecLock\tREG_DWORD\t0x1",
        "  ExecLock  REG_DWORD  0x1",
        "ExecLock REG_DWORD 0x1",
    ] {
        for lines in [vec![bad], vec![good, bad], vec![bad, good]] {
            let text = format!("\r\n{KEY}\r\n{}\r\n", lines.join("\r\n"));
            let loaded = group(&text);
            assert_eq!(loaded.path, Some(PathBuf::from(GPO_KEY)), "{lines:?}");
            assert_eq!(reason(loaded.policy), "a line under its key cannot be read");
        }
    }
    let text = format!("\r\n{KEY}\r\nrefused\r\n");
    assert!(matches!(group(&text).policy, Policy::Unusable { .. }));
    let below = format!("\r\n{KEY}\r\n{good}\r\n\r\n{KEY}\\Sub\r\n  x  REG_SZ  y\r\n");
    assert!(matches!(group(&below).policy, Policy::Managed(_)));
}

#[test]
fn a_job_answers_its_own_asks_only_without_a_ceiling_below_the_highest_tier() {
    for (json, allowed) in [
        ("{}", true),
        (r#"{"security":{"exec":{"maxAutoTier":"T4"}}}"#, true),
        (r#"{"security":{"exec":{"maxAutoTier":"T3"}}}"#, false),
        (r#"{"security":{"exec":{"maxAutoTier":7}}}"#, false),
        (
            r#"{"jobs":{"maxAutoTier":"T4"},"security":{"exec":{"maxAutoTier":"T0"}}}"#,
            false,
        ),
    ] {
        assert_eq!(job_auto_allowed(Some(&mc(json))), allowed, "{json}");
    }
}

#[test]
fn attachment_copies_are_kept_while_the_policy_cannot_be_used() {
    let t = Temp::new();
    let days = |body: &str| attachment_retention_days(&t.policy(body, None));
    assert_eq!(days("{ no"), None);
    let normal = Some(ATTACH_LIMITS.retention_days);
    let with = |v: &str| {
        days(&format!(
            r#"{{"security":{{"attachments":{{"retentionDays":{v}}}}}}}"#
        ))
    };
    assert_eq!(with("\"3\""), normal);
    assert_eq!(with("3"), Some(3));
    assert_eq!(attachment_retention_days(&Policy::Unmanaged), normal);
}

#[test]
fn a_source_in_force_that_cannot_be_read_requires_fips_and_one_that_is_not_says_nothing() {
    let t = Temp::new();
    let bad = t.file("bad.json", "{ no");
    let good = t.file("good.json", "{}");
    let by = |machine: &Path, variable: &Path| {
        load_policy_with(
            &PolicySources {
                machine: machine.to_path_buf(),
                variable: Some(variable.to_path_buf()),
                registry: GroupPolicy::Absent,
            },
            &|_, _| None,
        )
        .fips_by
    };
    assert_eq!(
        by(&bad, &good),
        ["the machine policy file, which cannot be read"]
    );
    assert!(by(&good, &bad).is_empty(), "{:?}", by(&good, &bad));
    assert_eq!(
        by(&t.0.join("none.json"), &bad),
        ["the LUCID_MANAGED_CONFIG policy file, which cannot be read"]
    );
}
