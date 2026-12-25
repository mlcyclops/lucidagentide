// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The command rules beside the shared cases of `command_cases.rs`: what the shells of Windows change, options and
//! settings that start a program, git's own files, and the organization's list and highest tier.

use lucid_policy::exec_policy::*;
use lucid_policy::json::Value;
use lucid_policy::managed_config::{ManagedConfig, ManagedExecPolicy, PolicyList, RiskTier};

use RiskTier::{T0, T1, T2, T3, T4};
use Shell::{Posix, Windows};

const GIT_FOLDER: &str = include_str!("../../../fixtures/policy_cases/git_folder_changes.json");

const ATTENDED: ExecOpts = ExecOpts {
    unattended: false,
    turn_allowed: false,
};

/// Each command that is not rated `tier`.
fn others(shell: Shell, tier: RiskTier, commands: &[&str]) -> Vec<String> {
    commands
        .iter()
        .map(|c| (c, classify_command_in(c, shell)))
        .filter(|(_, r)| r.tier != tier)
        .map(|(c, r)| format!("{shell:?} {c}: {} ({})", r.tier.as_str(), r.reason))
        .collect()
}

#[track_caller]
fn all(shell: Shell, tier: RiskTier, commands: &[&str]) {
    let wrong = others(shell, tier, commands);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- Windows ------------------------------------------------------------------------------------

/// T3 without a key, and covered by every list.
#[track_caller]
fn unread(commands: &[&str]) {
    let any = under(&["terraform"], None);
    for c in commands {
        let r = classify_command_in(c, Windows);
        assert_eq!((r.tier, r.key.as_deref()), (T3, None), "{c}");
        assert!(managed_denied(&any, &r).is_some(), "{c}");
        let looped = loop_exec_verdict(&any, &r, Some(T4));
        assert_eq!(looped, LoopVerdict::Block, "{c}");
    }
}

#[test]
fn a_line_that_the_shells_of_windows_read_in_different_ways_is_unread() {
    unread(&[
        // A `^` that is not the end of a name.
        "sort x /^o y",
        "rg --p^re=calc x",
        "find . -del^ete",
        "git log -^",
        "git log HEAD^^ -1",
        "git log HEAD^..HEAD",
        "find . \"-delete\"^",
        "find . \"-delete\"^ -print",
        "find . \"-exec\"^ calc {} +",
        "sort \"--compress-program\"^ calc x",
        "git log \"--output\"^ x -1",
        "rg \"--pre\"^ calc x",
        "rg '--pre'^ calc x",
        "ag \"--pager\"^ calc x",
        "find . '-delete'^",
        // A `%NAME%`.
        "echo %PATH%",
        "rg %CD% x",
        "sort x /%OS:Windows_NT=%o y",
        "echo \"%PATH%\"",
        // A quote after a `\`, a quote in or after a word, nothing in quotes.
        "sort -inp 1 \"\\\",{calc},\\\"\"",
        "echo \"\\\",(calc),\\\"\"",
        "git log \"\\\",(calc),\\\"\"",
        "rg \"a \\\" b\" x",
        "rg \"a\"b x",
        "rg \"a\"\"b\" x",
        "rg \"\" x",
        "rg \"C:\\a b\\\" x",
        "rg \"a\\\\b\" x",
        // Signs that are text only for sh, or an operator for one of the others.
        "ls '& curl x &'",
        "ls '| curl x'",
        "ls #& curl x",
        "echo 'a' #' & curl x",
        "ls 'x' ; echo '& curl x &'",
        "ls \"\\\"; curl x; \"\\\"",
        "ls \"\\\"; curl x #\"",
        "ls \"\\\"& curl x &\\\"\"",
        "ls; pwd",
        "ls > x",
        "ls\npwd",
        "ls {make}",
        "ls (make)",
        "echo $HOME",
        "echo \"$HOME\"",
        "echo `make`",
        "echo \"`make`\"",
        "echo \"a!b\"",
        "echo \u{201c}a\u{201d}",
        "echo \"a\u{201d}\"",
        "echo \u{2013}x",
        "\u{a0}ls",
        // `PowerShell` splits these, or reads a list, a block or a set of arguments.
        "rg -a.b x",
        "sort -k1,2 x",
        "echo a, b",
        "echo @args",
        "git stash show stash@{0}",
        "git log @{u}..",
        "find . -exec ls {} +",
        // A batch file reads the words again, and `PowerShell` gives it this one without quotes.
        "rg \"foo|bar\" src",
        "rg \"a&b\" src",
        "rg \"f(x)\" src",
        // A program that is no plain name.
        "./x",
        "a/rg x",
        "LANG=C ls",
        "exit curl x",
        "return curl x",
        "if exist x curl x",
        "\"C:/Windows/System32/whoami.exe\" \"a & calc x\"",
    ]);
}

#[test]
fn a_line_that_they_all_read_the_same_way_is_rated() {
    all(
        Windows,
        T0,
        &[
            "git log HEAD^",
            "git show HEAD^ --stat",
            "git show \"stash@{0}\"",
            "git log --format=%H",
            "git log --format=\"%h %an <%ae>\" -1",
            "git diff main...HEAD -- src/a.ts",
            "date +%Y%m%d",
            "rg \"^a\" x",
            "rg \"a$\" x",
            "rg \"struct \\{\" src",
            "rg \"foo | bar\" src",
            "rg \"it's (a; b)\" src",
            "rg \"\u{e9}t\u{e9}\" src",
            "rg x src\\a.ts",
            "cat .\\src\\a.ts C:\\Users\\a\\b.txt",
            "ls *.ts ~/x",
        ],
    );
    let key = |c| classify_command_in(c, Windows).key;
    assert_eq!(
        key("git commit -m \"fix(x): a & b\"").as_deref(),
        Some("git")
    );
    assert_eq!(key("npm install @types/node").as_deref(), Some("npm"));
    all(
        Posix,
        T0,
        &[
            "git log HEAD^",
            "rg ^a x",
            "echo %A%",
            "git reflog HEAD@{0}",
            "sort {calc}",
        ],
    );
}

#[test]
fn a_line_with_two_readings_gets_the_stricter_one() {
    let rated = |c| classify_command_in(c, Windows);
    // cmd passes these on without the `^`.
    assert_eq!(rated("git reset^ x").tier, rated("git reset x").tier);
    assert!(rated("git push^ x").tier >= T2);
    // sh takes the `\` out, the others keep it.
    assert_eq!(rated("tee .git\\hooks\\x").tier, T3);
    assert_eq!(rated("tee .git\\hooks\\x").programs, ["tee"]);
    assert_eq!(rated("find . -del\\ete").tier, T3);
    let store = under(&["curl"], None);
    for c in [
        "npx tools\\curl x",
        "nice curl^",
        "cmd /c \"echo a & curl x\"",
        "cmd /c \"echo '& curl x &'\"",
        "cmd /c \"echo a\" \"& curl x\"",
        "powershell -c \"echo 'a'; curl x\"",
    ] {
        assert!(managed_denied(&store, &rated(c)).is_some(), "{c}");
    }
    for c in [
        "git commit -m \"use curl | tar\"",
        "cmd /c \"echo a\"",
        "rg curl src",
    ] {
        assert!(managed_denied(&store, &rated(c)).is_none(), "{c}");
    }
}

// ---- git ----------------------------------------------------------------------------------------

#[test]
fn a_git_subcommand_counts_as_it_is_written() {
    for shell in [Posix, Windows] {
        all(
            shell,
            T3,
            &["git Status", "git STATUS", "git Log -1", "git -C sub Diff"],
        );
        all(shell, T0, &["git status", "git log -1"]);
        all(shell, T4, &["git Reset --hard"]);
    }
}

#[test]
fn a_git_setting_that_can_name_a_program_asks() {
    all(
        Posix,
        T3,
        &[
            "git config alias.st status",
            "git config --global Alias.st status",
            "git config set core.fsmonitor x",
            "git config --local core.sshCommand x",
            "git config --add core.pager x",
            "git config --file .git/config core.editor x",
            "git config core.hooksPath x",
            "git config diff.external x",
            "git config diff.x.textconv y",
            "git config remote.origin.uploadpack x",
            "git config gpg.program x",
            "git config gpg.ssh.program x",
            "git config credential.helper x",
            "git config credential.https://example.com.helper x",
            "git config filter.a.clean x",
            "git config merge.a.driver x",
            "git config pager.log x",
            "git config include.path x",
            "git config includeIf.gitdir:x.path y",
            "git config --replace-all url.x.insteadOf y",
            "git config --rename-section a alias",
            "git clone --template=x y",
            "git init --template x",
        ],
    );
    all(
        Posix,
        T1,
        &[
            "git config user.name x",
            "git config set pull.rebase true",
            "git config a.b c",
        ],
    );
    all(
        Posix,
        T0,
        &[
            "git config --get core.pager",
            "git config core.editor",
            "git config --list",
        ],
    );
}

#[test]
fn options_that_check_a_signature_or_unpack_start_a_program() {
    all(
        Posix,
        T3,
        &[
            "git tag -v v1",
            "git tag --verify v1",
            "git verify-commit HEAD",
            "git verify-tag v1",
            "git log --show-sig",
            "git stash list --format=%GK",
            "git tag --sort=signature:key",
            "git tag --sort -signature",
            "git for-each-ref '--format=%(signature:key)'",
            "file -z a.gz",
            "file -bz a.gz",
            "file -Z a.gz",
            "file --uncompress a.gz",
        ],
    );
    all(
        Posix,
        T2,
        &[
            "git send-email x.patch",
            "git svn fetch",
            "git p4 sync",
            "git imap-send",
        ],
    );
    all(
        Posix,
        T0,
        &["file a.gz", "file -b x", "git tag -l v1", "git tag -n3"],
    );
    all(Posix, T1, &["git tag -a v1 -m 'v v'", "git tag -mv v1"]);
}

#[test]
fn a_call_that_throws_work_away_is_destructive() {
    all(
        Posix,
        T3,
        &[
            "git checkout -- .",
            "git checkout .",
            "git checkout HEAD -- .",
            "git checkout -f",
            "git checkout -qf main",
            "git checkout --force main",
            "git restore .",
            "git restore --staged --worktree .",
            "git restore -SW :/",
            "git switch --discard-changes main",
            "git switch -f main",
            "git push origin :main",
            "git push origin :refs/heads/main",
        ],
    );
    all(
        Posix,
        T4,
        &[
            "git reset --h",
            "git reset --ha",
            "git reset --hard",
            "git reset --h HEAD~1",
        ],
    );
    all(
        Posix,
        T1,
        &[
            "git checkout main",
            "git checkout -b fix",
            "git checkout -bf",
            "git checkout -- a.rs",
            "git restore --staged .",
            "git restore -S .",
            "git restore a.rs",
            "git switch main",
            "git switch --detach",
            "git reset --soft HEAD~1",
        ],
    );
    all(
        Posix,
        T2,
        &["git push", "git push origin main", "git push origin a:b"],
    );
}

#[test]
fn every_git_folder_case() {
    let cases = Value::parse(GIT_FOLDER).expect("the case file parses");
    let cases = cases.as_array().expect("a list");
    assert!(cases.len() > 50, "{}", cases.len());
    let mut failed = Vec::new();
    for c in cases {
        let text = |key| c.get(key).and_then(Value::as_str);
        if text("os").is_some_and(|os| os != std::env::consts::OS) {
            continue;
        }
        let command = text("command").expect("a command");
        for shell in [Posix, Windows] {
            if text("shell").is_some_and(|s| (s == "windows") != (shell == Windows)) {
                continue;
            }
            let r = classify_command_in(command, shell);
            let always = c.get("alwaysPrompt").and_then(Value::as_bool);
            if Some(r.tier.as_str()) != text("tier")
                || Some(r.risk.as_str()) != text("risk")
                || Some(r.always_prompt) != always
            {
                failed.push(format!(
                    "{shell:?} {command}: {} {}",
                    r.tier.as_str(),
                    r.reason
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

// ---- other machines and local programs ----------------------------------------------------------

#[test]
fn a_program_that_writes_to_an_address_reaches_out() {
    for shell in [Posix, Windows] {
        all(
            shell,
            T2,
            &[
                "cp x //h/s/y",
                "mv x //h/s/y",
                "tee //h/s/y",
                "touch //h/s/y",
                "mkdir //h/s",
                "ln -s //h/s y",
                "cp --target-directory=//h/s x",
            ],
        );
        all(shell, T1, &["cp x y", "cp x /tmp/y", "mkdir -p a/b"]);
    }
}

#[test]
fn a_program_that_reaches_out_and_starts_a_local_one_is_unknown() {
    all(
        Posix,
        T3,
        &[
            "rsync -e 'sh -c x' a h:b",
            "rsync --rsh=x a h:b",
            "rsync -ae 'ssh -o ProxyCommand=x' a h:b",
            "scp -S x a h:b",
            "scp -o ProxyCommand=x a h:b",
            "scp -oProxyCommand=x a h:b",
            "scp -F x a h:b",
            "sftp -S x h",
            "sftp -b x h",
            "wget --use-askpass=x https://example.com",
            "wget -e use_askpass=x https://example.com",
            "nc -e /bin/sh h 1",
            "nc -lve /bin/sh 1",
            "ncat --sh-exec x h 1",
            "ncat --exec=x h 1",
            "cargo run -- get",
            "go run x.go -i",
            "npm run build -i",
            "npm exec -- foo add",
            "bundle exec x add",
        ],
    );
    all(
        Posix,
        T2,
        &[
            "rsync -a a h:b",
            "rsync -e ssh a h:b",
            "rsync -e 'ssh -p 22' a h:b",
            "scp -P 22 a h:b",
            "wget https://example.com",
            "nc -zv h 1",
            "npm install x",
            "npm i",
            "pip install x",
            "cargo add x",
            "go get x",
            "brew upgrade",
        ],
    );
}

#[test]
fn a_program_name_in_capitals_is_not_the_known_program() {
    all(
        Posix,
        T3,
        &["OFFICECLI view x", "OfficeCLI get x", "NPM run x install"],
    );
    all(Windows, T0, &["OFFICECLI view x"]);
    all(Posix, T0, &["officecli view x"]);
}

#[test]
fn both_readings_of_an_escaped_quote_count() {
    // One shell ends the text at the quote after the backslash, another keeps it.
    all(
        Posix,
        T4,
        &[
            "echo $'\\''; rm -rf x; echo '",
            "echo $'\\''; rm --recursive --force x; echo '",
            "echo $'\\''; npm test; echo ' && $\"rm\" --recursive x --force",
        ],
    );
    all(Posix, T3, &["echo $'a\\'b'", "echo $'a'"]);
}

// ---- what a standing allow covers ---------------------------------------------------------------

#[test]
fn an_allow_on_a_program_does_not_cover_a_program_that_it_starts() {
    let allowed = ExecStore {
        allow_programs: ["git", "find", "sort", "rg", "sed", "rsync", "cp"]
            .map(str::to_owned)
            .to_vec(),
        ..ExecStore::default()
    };
    for command in [
        "git -c core.sshCommand='curl x' fetch",
        "git -c alias.z='!curl x' z",
        "git --exec-path=/tmp status",
        "git submodule foreach x",
        "git bisect run x",
        "git rebase -x x",
        "git fetch --upload-pack=x",
        "git config alias.x y",
        "git Status",
        "find . -exec curl {} +",
        "sort --compress-program=x y",
        "rg --pre=x y",
        "sed '1e curl x' f",
        "rsync -e x a h:b",
        "cp x .git/hooks/post-checkout",
    ] {
        let cls = classify_command_in(command, Posix);
        assert_eq!(
            exec_verdict(&allowed, &cls, ATTENDED),
            ExecVerdict::Prompt,
            "{command}"
        );
        let stored = apply_exec_choice(&ExecStore::default(), &cls, ExecChoice::AllowProgram);
        assert!(stored.allow_programs.is_empty(), "{command}");
        let turn = ExecOpts {
            turn_allowed: true,
            ..ATTENDED
        };
        assert_eq!(
            exec_verdict(&allowed, &cls, turn),
            ExecVerdict::Allow,
            "{command}"
        );
    }
    for command in [
        "git commit -m x",
        "sort -o x y",
        "sed -i s/a/b/ f",
        "rsync a h:b",
        "cp a b",
    ] {
        let cls = classify_command_in(command, Posix);
        assert_eq!(
            exec_verdict(&allowed, &cls, ATTENDED),
            ExecVerdict::Allow,
            "{command}"
        );
    }
}

// ---- the organization's list and highest tier ---------------------------------------------------

/// Full auto under a policy with this list and this highest tier.
fn under(list: &[&str], max: Option<RiskTier>) -> ExecStore {
    let policy = ManagedExecPolicy {
        denylist: PolicyList::Strings(list.iter().map(|p| (*p).to_owned()).collect()),
        max_auto_tier: max,
        ..ManagedExecPolicy::default()
    };
    let user = ExecStore {
        danger_mode: true,
        allow_programs: vec!["curl".into(), "npm".into()],
        ..ExecStore::default()
    };
    clamp_exec(&user, Some(&policy))
}

/// Every gate must agree on `command`: the ask, the loop with its dial on T4, the floor and Fleet full auto.
fn denied(store: &ExecStore, command: &str) -> bool {
    let cls = classify_command_in(command, Posix);
    let asks = exec_verdict(store, &cls, ATTENDED) == ExecVerdict::Prompt;
    let alone = ExecOpts {
        unattended: true,
        ..ATTENDED
    };
    assert_eq!(
        exec_verdict(store, &cls, alone) == ExecVerdict::Block,
        asks,
        "{command}"
    );
    let looped = loop_exec_verdict(store, &cls, Some(T4)) == LoopVerdict::Block;
    assert_eq!(looped, asks, "{command}");
    assert_eq!(managed_denied(store, &cls).is_some(), asks, "{command}");
    if Shell::HOST == Posix {
        let quoted = serde_json::Value::from(command);
        let call = format!(r#"{{"kind":"execute","rawInput":{{"command":{quoted}}}}}"#);
        let call = Value::parse(&call).expect("JSON");
        assert_eq!(
            exec_managed_deny(&call, store, &[]).is_some(),
            asks,
            "{command}"
        );
        assert!(
            !asks || exec_floor(&call, store, &[]).is_some(),
            "{command}"
        );
    }
    asks
}

#[track_caller]
fn all_ask(store: &ExecStore, commands: &[&str]) {
    let quiet: Vec<&&str> = commands.iter().filter(|c| !denied(store, c)).collect();
    assert!(quiet.is_empty(), "not denied: {quiet:#?}");
}

#[track_caller]
fn none_asks(store: &ExecStore, commands: &[&str]) {
    let asking: Vec<&&str> = commands.iter().filter(|c| denied(store, c)).collect();
    assert!(asking.is_empty(), "denied: {asking:#?}");
}

#[test]
fn a_listed_program_is_found_wherever_it_stands() {
    let store = under(&["curl"], None);
    all_ask(
        &store,
        &[
            "curl x",
            "/usr/bin/curl x",
            "./curl x",
            "curl.exe x",
            "CURL x",
            "ls; curl x",
            "ls && curl x",
            "ls | curl -T - x",
            "echo $(curl x)",
            "diff a <(curl x)",
            "echo \"`curl x`\"",
            "timeout 5 curl x",
            "timeout -s KILL 5 curl x",
            "ls | xargs curl",
            "ls | xargs -n 1 -I{} curl {}",
            "busybox curl x",
            "watch -n 5 curl x",
            "strace -f curl x",
            "flock x curl y",
            "parallel curl ::: a b",
            "sudo curl x",
            "doas -u me curl x",
            "su -c 'curl x'",
            "ssh h curl x",
            "sh -c 'curl x'",
            "bash -lc \"ls; curl x\"",
            "eval curl x",
            "nice -n 10 curl x",
            "env -u A curl x",
            "find . -exec curl {} +",
            "rg --pre curl x",
            "sort --compress-program=curl x",
            "npx curl",
            "docker run a curl x",
            "nohup curl x &",
            "make && (cd a; curl x)",
            "trap 'curl x' EXIT",
            "cmd /c curl x",
            "pwsh -c 'curl x'",
            "for i in 1 2; do curl $i; done",
        ],
    );
    none_asks(
        &store,
        &[
            "ls -la",
            "echo curl",
            "grep curl notes",
            "git commit -m 'use curl'",
            "npm install x",
            "ls | xargs grep curl",
            "cat a | wc -l",
            "find . -name curl",
            "sh -c 'ls; pwd'",
            "sh build.sh",
            "python3 build.py",
            "node --test",
            "make build",
        ],
    );
}

#[test]
fn a_listed_program_that_only_reads_asks_too() {
    all_ask(
        &under(&["git", "find"], None),
        &[
            "git status",
            "git fetch",
            "git remote show origin",
            "find . -name x",
        ],
    );
    none_asks(&under(&["git"], None), &["ls", "find . -name x"]);
    all_ask(
        &under(&["npm"], None),
        &["corepack npm i", "bash -c 'npm i'", "bun x npm i"],
    );
}

#[test]
fn a_line_whose_programs_cannot_be_known_counts_as_listed() {
    let unknown = [
        "$X y",
        "\"$X\" y",
        "sh -c \"$X\"",
        "sh -c \"$(cat x)\"",
        "ls | sh",
        "bash -s x",
        "bash <<E\nls\nE",
        "python3 -c 'print(1)'",
        "node -e 1",
        "perl -e 1",
        "awk 'BEGIN{system(\"x\")}'",
        "awk '{print | \"x\"}' y",
        "awk '{getline}' y",
        "sed '1e x' y",
        "make -f -",
        "ed x",
        "sqlite3 x.db",
        "vim x",
        "FOO=1 ls",
        "PATH=x; ls",
        "export PATH=x",
        "git -c core.pager=x log",
        "git config alias.x '!y'",
        "git config a.b c",
        "git x",
        "git Status",
        "git verify-tag x",
        "rg -z x",
        "xargs -I{} {} x",
        "ls 'x",
        "let 'a[$(x)]=1'",
        "eval \"$X\"",
    ];
    all_ask(&under(&["terraform"], None), &unknown);
    // Without a list nothing changes.
    none_asks(&under(&[], None), &unknown);
    none_asks(
        &under(&["terraform"], None),
        &[
            "LANG=C ls",
            "git config user.name x",
            "git status",
            "awk '{print $1}' x",
            "sed -n 1p x",
            "cat <<E\nx\nE",
            "bash -n x.sh",
            "python3 --version",
            "make",
        ],
    );
    let long = format!("ls {}", "a".repeat(70_000));
    assert!(denied(&under(&["terraform"], None), &long));
    for c in ["rg --p^re=curl x", "sort -inp 1 {curl}", "echo %NAME%"] {
        let cls = classify_command_in(c, Windows);
        assert!(
            managed_denied(&under(&["terraform"], None), &cls).is_some(),
            "{c}"
        );
    }
}

#[test]
fn an_entry_is_a_name_in_any_spelling_or_stands_for_every_program() {
    for entry in [
        "wget",
        " WGET ",
        "/usr/bin/wget",
        "C:\\x\\wget.exe",
        "wget.EXE",
        "wget.cmd",
    ] {
        let store = under(&[entry], None);
        all_ask(&store, &["wget x", "/usr/bin/wget x"]);
        none_asks(&store, &["ls", "npm test"]);
    }
    for entry in [
        "*",
        "w*",
        "wge?",
        "\"wget\"",
        "'wget'",
        "wget,curl",
        "wget;curl",
        "/usr/bin/",
        "C:\\x\\",
        "",
        "  ",
    ] {
        all_ask(&under(&[entry], None), &["ls", "npm test"]);
        all_ask(&under(&["make", entry], None), &["ls"]);
    }
    // The same through the text of a policy, where an entry may also have the wrong type.
    for list in [
        r#"["make",""]"#,
        r#"["make",7]"#,
        r#""make""#,
        r#"[" "]"#,
        r#"["ma*"]"#,
    ] {
        let text = format!(r#"{{"security":{{"exec":{{"denylist":{list}}}}}}}"#);
        let policy = ManagedConfig::parse(&text).expect("a policy").exec_policy();
        let store = clamp_exec(&ExecStore::default(), policy.as_ref());
        all_ask(&store, &["ls"]);
    }
    // An entry in the user's own file reads the same without a policy.
    let own = ExecStore {
        danger_mode: true,
        deny_programs: vec!["Wget.exe".into()],
        ..ExecStore::default()
    };
    all_ask(&own, &["wget x"]);
    none_asks(&own, &["ls"]);
}

#[test]
fn an_allow_leaves_the_list_when_the_entry_names_it_in_another_spelling() {
    assert_eq!(under(&["/usr/bin/Curl.exe"], None).allow_programs, ["npm"]);
}

#[test]
fn the_highest_tier_holds_for_every_standing_answer() {
    let one = under(&[], Some(T1));
    none_asks(&one, &["ls", "mkdir a", "git commit -m x"]);
    all_ask(&one, &["npm install x", "curl x", "foo", "rm -rf x"]);
    let turn = ExecOpts {
        turn_allowed: true,
        ..ATTENDED
    };
    assert_eq!(
        exec_verdict(&one, &classify_command("npm i"), turn),
        ExecVerdict::Prompt
    );
    none_asks(&under(&[], Some(T4)), &["rm -rf x"]);
    let text = |tier: &str| {
        let text = format!(r#"{{"security":{{"exec":{{"maxAutoTier":{tier}}}}}}}"#);
        let policy = ManagedConfig::parse(&text).expect("a policy").exec_policy();
        clamp_exec(
            &ExecStore {
                danger_mode: true,
                ..ExecStore::default()
            },
            policy.as_ref(),
        )
    };
    all_ask(&text("\"T9\""), &["mkdir a"]);
    none_asks(&text("null"), &["rm -rf x"]);
    // The loop follows its dial below the ceiling.
    let mkdir = classify_command("mkdir a");
    assert_eq!(loop_exec_verdict(&one, &mkdir, Some(T1)), LoopVerdict::Auto);
    assert_eq!(
        loop_exec_verdict(&one, &mkdir, Some(T0)),
        LoopVerdict::Block
    );
}

#[test]
fn an_ask_without_a_readable_command_counts_as_listed() {
    let store = under(&["terraform"], None);
    let deny =
        |call: &str| exec_managed_deny(&Value::parse(call).expect("JSON"), &store, &[]).is_some();
    assert!(deny(
        r#"{"kind":"execute","rawInput":{"command":["ls","-l"]}}"#
    ));
    assert!(deny(r#"{"kind":"execute","title":"ls"}"#));
    assert!(deny(r#"{"title":"eval","rawInput":{"code":"1 + 1"}}"#));
    assert!(!deny(r#"{"kind":"execute","rawInput":{"command":"ls"}}"#));
}

/// Texts that would be slow for a reader that goes back, or that starts one text in another again and again.
#[test]
fn the_programs_of_long_texts_are_found_in_bounded_time() {
    let start = std::time::Instant::now();
    for unit in [
        "eval ",
        "sh -c ",
        "$(",
        "xargs ",
        "timeout 5 ",
        "find -exec ",
        "cmd /c ",
        "pwsh -c ",
        "<<E\n",
        "case x in ",
        "env ",
        "docker run ",
        "foo bar",
        "a b1 ",
        "`\\`",
        "powershell -x y ",
        "%a:",
    ] {
        let command = format!("x {}x", unit.repeat(65_000 / unit.len()));
        classify_command_in(&command, Posix);
        classify_command_in(&command, Windows);
    }
    // Over 30 s on a loaded machine. A reader that starts again and again would take many minutes.
    assert!(start.elapsed().as_secs() < 120, "{:?}", start.elapsed());
}
