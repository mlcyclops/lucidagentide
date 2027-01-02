// Contract AC-2b-D section 16.1, slice d-scripts: the four install script bodies (deploy/*.sh, embedded by
// src/deploy_scripts.rs), read as files. Static checks: `bash -n` on each served script, `shellcheck` when present,
// the exact last line, the 13.6 words, no code option, the terminal on every enroll call, the firewall table, the
// coturn ranges and the Docker wrapper. Then a stub host (fake `curl`, `apt-get`, `systemctl`, `nft`, `ss`, `docker`
// and a fake relay program, every file under LUCID_DEPLOY_PREFIX) runs install, rerun, rerun after a failure at the
// firewall step, rerun from another console, a downgrade, uninstall online and offline, and the refusals, and checks
// the files written and the commands called. The stub runs need bash, flock and setsid (util-linux); without them
// those tests print a note and pass, as the Node.js tests of console_assets.rs do.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const MEET_LINUX: &str = include_str!("../deploy/meet-linux.sh");
const SPOKES_LINUX: &str = include_str!("../deploy/spokes-linux.sh");
const MEET_DOCKER: &str = include_str!("../deploy/meet-docker.sh");
const SPOKES_DOCKER: &str = include_str!("../deploy/spokes-docker.sh");

const BODIES: [(&str, &str); 4] = [("meet-linux", MEET_LINUX), ("spokes-linux", SPOKES_LINUX), ("meet-docker", MEET_DOCKER), ("spokes-docker", SPOKES_DOCKER)];
const LAST_LINE: &str = "{ main \"$@\"; exit $?; }";

/// The 10 header lines of 5.1.
fn header(console: &str, pins: &str, version: &str, arch: &str, sha: &str, profile: &str, enrollment: &str) -> String {
    format!(
        "#!/usr/bin/env bash\n# Lucid relay installer served by a Lucid Admin Console. Read it before you run it.\nLUCID_CONSOLE='{console}'\nLUCID_PINS='{pins}'\nLUCID_VERSION='{version}'\nLUCID_ARCH='{arch}'\nLUCID_SHA256='{sha}'\nLUCID_PROFILE='{profile}'\nLUCID_ENROLLMENT='{enrollment}'\n# The lines below are the same for every console; their SHA-256 is in SHA256SUMS.\n"
    )
}

fn empty_header() -> String {
    header("", "", "", "", "", "", "")
}

fn which(name: &str) -> Option<String> {
    // Git Bash reports POSIX paths such as /usr/bin/bash. CreateProcess
    // needs the native path, not the WSL launcher with the same name.
    let command = if cfg!(windows) {
        format!(r#"p=$(command -v {name}) && cygpath -am "$p""#)
    } else {
        format!("command -v {name}")
    };
    let out = Command::new("sh").arg("-c").arg(command).output().ok()?;
    let p = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !p.is_empty()).then_some(p)
}

// ---- static checks ----

#[test]
fn last_line_is_the_runner_and_main_holds_every_step() {
    for (name, body) in BODIES {
        let last = body.trim_end_matches('\n').lines().last().unwrap();
        assert_eq!(last, LAST_LINE, "{name}");
        assert!(body.ends_with("{ main \"$@\"; exit $?; }\n"), "{name}: one newline after the last line");
        // Outside main only comments and the last line: a cut download runs nothing (L1).
        let lines: Vec<&str> = body.lines().collect();
        let start = lines.iter().position(|l| *l == "main() {").unwrap_or_else(|| panic!("{name}: no main"));
        assert!(lines[..start].iter().all(|l| l.starts_with('#')), "{name}: only comments before main");
        assert_eq!(lines[lines.len() - 2], "}", "{name}: main closes right before the last line");
        assert_eq!(lines.iter().filter(|l| l.starts_with("main()")).count(), 1, "{name}: one function main");
        assert!(body.contains("\tset -euo pipefail\n\tumask 077\n"), "{name}");
        let cleanup = lines.iter().any(|line| line.trim_start().starts_with("trap ") && line.ends_with(" EXIT"));
        assert!(body.contains("mktemp -d") && cleanup && body.contains(r#"rm -rf "$LUCID_TMP""#), "{name}: temporary folder removed on exit");
        assert!(body.contains("flock -n 9") && body.contains("/run/lucid-relay-deploy.lock"), "{name}: one run at a time");
    }
}

#[test]
fn bash_parses_every_served_script_and_shellcheck_when_present() {
    let Some(bash) = which("bash") else {
        eprintln!("bash not found: skipping bash -n");
        return;
    };
    let shellcheck = which("shellcheck");
    for (name, body) in BODIES {
        for head in [header("https://[2001:db8::1]:8444", "sha256//AAAA=;sha256//BBBB=", "0.2.0", "x86_64", &"a".repeat(64), "standard", "en_0123456789abcdef"), empty_header()] {
            let script = format!("{head}{body}");
            assert_eq!(head.lines().count(), 10);
            let mut child = Command::new(&bash).arg("-n").stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
            std::io::Write::write_all(child.stdin.as_mut().unwrap(), script.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{name}: bash -n: {}", String::from_utf8_lossy(&out.stderr));
            // A cut download is a syntax error, never a partial run.
            let cut = &script[..script.len() - LAST_LINE.len() - 30];
            let mut child = Command::new(&bash).arg("-n").stdin(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
            std::io::Write::write_all(child.stdin.as_mut().unwrap(), cut.as_bytes()).unwrap();
            assert!(!child.wait_with_output().unwrap().status.success(), "{name}: a cut body must not parse");
            if let Some(sc) = &shellcheck {
                let mut child = Command::new(sc).args(["-s", "bash", "-S", "warning", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
                std::io::Write::write_all(child.stdin.as_mut().unwrap(), script.as_bytes()).unwrap();
                let out = child.wait_with_output().unwrap();
                assert!(out.status.success(), "{name}: shellcheck: {}", String::from_utf8_lossy(&out.stdout));
            }
        }
    }
    if shellcheck.is_none() {
        eprintln!("shellcheck not found: skipped");
    }
}

/// SC-1d and SC-1f: the cloud node bootstraps (cloud-init runs them) parse, pass shellcheck when present, sign
/// nothing with a stored key and hand the join to meet-linux.sh with their provider's --attest.
#[test]
fn the_cloud_bootstraps_parse_and_attest_with_their_provider() {
    let boots = [
        ("azure", include_str!("../deploy/azure/node-bootstrap.sh")),
        ("aws", include_str!("../deploy/aws/node-bootstrap.sh")),
        ("gcp", include_str!("../deploy/gcp/node-bootstrap.sh")),
    ];
    for (cloud, body) in boots {
        assert!(body.contains(&format!("--attest {cloud} --relay \"$relay\"")), "{cloud}");
        assert!(body.contains("[ \"$got\" = \"$script_sha\" ]"), "{cloud}: the installer's SHA-256 is pinned");
        assert!(!body.contains("aws_access_key_id") && !body.contains("private_key_id"), "{cloud}: no stored key");
    }
    let Some(bash) = which("bash") else {
        eprintln!("bash not found: skipping bash -n");
        return;
    };
    let shellcheck = which("shellcheck");
    for (cloud, body) in boots {
        let mut child = Command::new(&bash).arg("-n").stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), body.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success(), "{cloud}: bash -n: {}", String::from_utf8_lossy(&out.stderr));
        if let Some(sc) = &shellcheck {
            let mut child = Command::new(sc).args(["-s", "bash", "-S", "warning", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            std::io::Write::write_all(child.stdin.as_mut().unwrap(), body.as_bytes()).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{cloud}: shellcheck: {}", String::from_utf8_lossy(&out.stdout));
        }
    }
}

#[test]
fn no_long_dashes_and_no_code_option() {
    for (name, body) in BODIES {
        assert!(!body.chars().any(|c| c == '\u{2014}' || c == '\u{2013}'), "{name}: long dash");
        assert!(body.is_ascii(), "{name}: ASCII only");
        for (i, _) in body.match_indices("--code") {
            assert!(body[i..].starts_with("--code-file"), "{name}: a code option at byte {i}");
        }
        assert!(!body.contains("LUCID_CODE"), "{name}: the code is never in the environment");
    }
}

#[test]
fn every_enroll_call_reads_from_the_terminal() {
    for (name, body) in BODIES {
        let calls: Vec<&str> = body.lines().filter(|l| l.contains("\"${eargs[@]}\"")).collect();
        assert!(!calls.is_empty(), "{name}");
        let mut tty = 0;
        for l in &calls {
            assert!(l.contains("</dev/tty") || l.contains("</dev/null"), "{name}: {l}");
            if l.contains("</dev/tty") {
                assert!(l.contains(">/dev/tty 2>&1"), "{name}: {l}");
                tty += 1;
            }
        }
        assert!(tty >= 1, "{name}: an enroll call on /dev/tty");
        // The /dev/null form runs only with --code-file and no terminal.
        assert!(body.contains("tty_ok() { (: </dev/tty) 2>/dev/null; }"), "{name}");
    }
}

#[test]
fn script_words_of_13_6() {
    let all = BODIES.iter().map(|(_, b)| *b).collect::<Vec<_>>().join("\n");
    let words = [
        "Usage: install (the default) or uninstall [--purge]. Options: --profile high or standard, --admins <emails>, --host <name>, --turn-host <name>, --clients <CIDRs>, --pki-dir <folder>, --ca <file>, --root <file>, --code-file <path>, --external-ip <public>[/<private>], --allow-peer <CIDR>, --ssh-from <CIDR>, --no-firewall, --firewall-force, --binary <path>, --console <url>, --pins <pins>.",
        "Run this as root (sudo).",
        "This installer supports Debian 12 or 13 and Ubuntu 22.04 or 24.04. This host is ",
        "This installer needs systemd.",
        "This console hands out the relay program for $arch; this host is $host_arch.",
        "No terminal to read the enrollment code from. Run the command in an interactive shell, or pass --code-file <path> (owned by root, mode 600) and --admins.",
        "At least 2 GB must be free under /opt and /var/lib.",
        "Port $port is already in use by $proc. Free it and run the command again.",
        "This host already runs a relay that was installed by hand. Use Already installed in the Admin Console to join it.",
        "Is this a government deployment? A yes uses the High security profile, which cannot be changed later. (yes or no) [yes]: ",
        "The CA file must be a self-signed P-256 CA certificate (ca.crt), never its key.",
        "This console serves Standard relays only. Install a High relay from your release media.",
        "The downloaded relay program does not match SHA-256 $sha. Nothing was installed.",
        "Relay program SHA-256: $got. It must match your release notes.",
        "The relay program does not run on this host: $why",
        "Pass --binary <path> with the verified lucid-relay from your release media.",
        "The folder must hold ca.crt, relay.crt and a matching relay.key, and relay.crt must come from ca.crt.",
        "Organization CA on this host: ",
        "The root file must be a P-256 public key (root.pub), never the private key.",
        "Organization root on this host: ",
        "Pass --root <file> with your organization root's public key.",
        "This host already has a firewall ($fw_kind_now). Open these ports in it: $PORT_WORDS.",
        "Other services listen on this host: $others. The firewall would close them. Run again with --firewall-force to close them, or --no-firewall and open $PORT_WORDS yourself.",
        "Firewall: SSH ($sshp) from $from; relay ports $PORT_WORDS; everything else closed. Local connections to this host's own public or LAN addresses follow the same rules; use 127.0.0.1 for other local services.",
        "No SSH service found; the firewall allows no SSH.",
        "The firewall on this host changed while installing, so no firewall table was written. Resolve it and run the command again; if the enrollment code was already used, make a new one in the Admin Console.",
        "This installer did not write a firewall here, so TURN may not relay to this host's own addresses. Calls between two people who both need TURN fail until you open UDP 49160 to 49260 toward ",
        " in your firewall and run again with --allow-peer for those addresses.",
        "Another run of this installer is in progress. Wait for it to finish.",
        "Install Docker Engine and its Compose plugin first.",
        "Docker is not offered under the High profile.",
        "Starting the relay and joining the console...",
        "The relay did not join within 2 minutes. Last log lines:",
        "This relay already belongs to this Admin Console. Updated the program to ",
        " and restarted it.",
        "This relay belongs to another Admin Console (${url:-unknown}). Nothing was changed.",
        "This host runs version $inst, newer than $version. Nothing was changed.",
        "Done. Relay https://$d_host on TCP 443; TURN $d_turn on UDP and TCP 3478, TCP 5349 and UDP 49160 to 49260.",
        "Done. Relay https://$d_host:8443. Add this entry to your hubs' relay directory:",
        "The relay left the Admin Console.",
        "The console was not reached; the relay removed its link here. Remove it in the Admin Console too.",
        "Removed the relay program and its services. Kept ",
        "; add --purge to delete them.",
        "This host was installed with the ",
        " profile. Uninstall with --purge to change it.",
    ];
    for w in words {
        assert!(all.contains(w), "missing words: {w}");
    }
    // The government question defaults to yes, meaning High (2.6).
    assert!(MEET_LINUX.contains("\"\" | yes | y | Yes | YES) profile=high") && SPOKES_LINUX.contains("\"\" | yes | y | Yes | YES) profile=high"));
}

#[test]
fn firewall_table_rules() {
    for (name, body) in [("meet-linux", MEET_LINUX), ("spokes-linux", SPOKES_LINUX)] {
        let lo: Vec<&str> = body.lines().map(str::trim).filter(|l| l.starts_with("iif lo")).collect();
        assert_eq!(lo, ["iif lo ip daddr 127.0.0.0/8 accept", "iif lo ip6 daddr ::1 accept"], "{name}: loopback narrowed (R3-H1)");
        assert!(body.contains("\t\tmeta pkttype broadcast udp sport 67 udp dport 68 accept\n"), "{name}: R3-L1");
        assert!(!body.lines().any(|l| l.contains("udp dport 68") && !l.contains("meta pkttype broadcast")), "{name}");
        assert!(body.contains("ip6 saddr fe80::/10 udp sport 547 udp dport 546 accept"), "{name}");
        assert!(body.contains("nd-router-advert") && body.contains("packet-too-big") && body.contains("nd-neighbor-solicit"), "{name}");
        assert!(body.contains("type filter hook input priority 0; policy drop;"), "{name}");
        assert!(body.contains("table inet lucid_relay\ndelete table inet lucid_relay\n"), "{name}: reload replaces only our table");
        assert!(!body.contains("flush ruleset") && !body.contains("/etc/nftables.conf\n"), "{name}");
        for l in ["After=nftables.service", "PartOf=nftables.service", "WantedBy=multi-user.target nftables.service", "RemainAfterExit=yes", "ExecStart=/usr/sbin/nft -f /etc/lucid-relay-firewall.nft", "ExecStop=-/usr/sbin/nft delete table inet lucid_relay"] {
            assert!(body.contains(l), "{name}: {l}");
        }
        assert!(body.contains("nft -c -f"), "{name}");
        for t in ["iptables-save", "ip6tables-save", "iptables-legacy-save", "ip6tables-legacy-save"] {
            assert!(body.contains(t), "{name}: {t}");
        }
        assert!(body.contains("systemctl show -p Listen --value ssh.socket") && body.contains("$4 == \"sshd\""), "{name}: SSH from sshd and ssh.socket");
        assert!(body.contains("RestartPreventExitStatus=78"), "{name}");
    }
    assert!(MEET_LINUX.contains("udp dport 49160-49260 accept") && MEET_LINUX.contains("tcp dport { 443, 3478, 5349 } accept"));
    assert!(SPOKES_LINUX.contains("tcp dport 8443 accept") && !SPOKES_LINUX.contains("49160"));
}

const DENIED: [&str; 15] = [
    "0.0.0.0-0.255.255.255",
    "10.0.0.0-10.255.255.255",
    "100.64.0.0-100.127.255.255",
    "127.0.0.0-127.255.255.255",
    "169.254.0.0-169.254.255.255",
    "172.16.0.0-172.31.255.255",
    "192.0.0.0-192.0.0.255",
    "192.168.0.0-192.168.255.255",
    "198.18.0.0-198.19.255.255",
    "224.0.0.0-255.255.255.255",
    "::1",
    "::ffff:0.0.0.0-::ffff:255.255.255.255",
    "64:ff9b::-64:ff9b::ffff:ffff",
    "fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    "fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
];

#[test]
fn coturn_template_and_docker_wrapper() {
    for (name, body) in [("meet-linux", MEET_LINUX), ("meet-docker", MEET_DOCKER)] {
        for r in DENIED {
            assert!(body.split(|c: char| c.is_whitespace() || c == ';').any(|t| t == r), "{name}: denied range {r}");
        }
        assert!(body.contains("no-multicast-peers") && body.contains("use-auth-secret"), "{name}");
    }
    // coturn 4.6 refuses `no-loopback-peers` as a bad option (loopback is in the denied ranges); TURN relays UDP only
    assert!(!MEET_LINUX.contains("no-loopback-peers") && MEET_LINUX.contains("\nno-tcp-relay\n"), "meet-linux TURN options");
    assert!(MEET_LINUX.contains("cert=$3\npkey=$4\n") && MEET_LINUX.contains("/etc/coturn/lucid/turn.crt /etc/coturn/lucid/turn.key"));
    assert!(MEET_DOCKER.contains("cert=$STATE/pki/current/relay.crt\npkey=$STATE/pki/current/relay.key\n"));
    assert!(MEET_DOCKER.contains("say \"denied-peer-ip=$a\"") && !MEET_DOCKER.contains("allowed-peer-ip=$a"), "Docker denies the host's own addresses");
    for l in ["PathChanged=/var/lib/lucid-meet/pki/current", "PathModified=/var/lib/lucid-meet/pki", "systemctl try-restart coturn"] {
        assert!(MEET_LINUX.contains(l), "{l}");
    }
    for (name, body) in [("meet-docker", MEET_DOCKER), ("spokes-docker", SPOKES_DOCKER)] {
        assert!(body.contains("    init: true\n    restart: unless-stopped\n    read_only: true\n"), "{name}");
        assert!(body.contains("trap 'if [ -n \"$child\" ]; then kill -TERM \"$child\" 2>/dev/null; fi' TERM INT"), "{name}: TERM reaches the relay");
        assert!(body.contains("if [ \"$rc\" -eq 78 ]; then") && body.contains("\tsleep infinity &\n\tchild=$!\n\twait \"$child\"\n"), "{name}: exit 78 is a waited sleep");
        assert!(body.contains("FROM debian:13-slim@$DEBIAN_DIGEST") && body.contains("USER 10001"), "{name}");
        assert!(body.contains("COPY lucid-deploy /usr/local/lib/lucid-deploy") && body.contains("chmod 0444 /usr/local/lib/lucid-deploy"), "{name}");
        assert!(body.contains("docker image rm -f \"$run_image\""), "{name}: the enroll image is removed");
        // The runtime Dockerfile never holds a marker.
        let runtime = body.split("cat >\"$ctx/Dockerfile\" <<EOF").nth(1).unwrap().split("\nEOF\n").next().unwrap();
        assert!(!runtime.contains("lucid-deploy"), "{name}");
        assert!(body.contains("die \"Docker is not offered under the High profile.\""), "{name}");
    }
    assert!(MEET_DOCKER.contains("    network_mode: host\n") && MEET_DOCKER.contains("entrypoint: [\"/usr/local/bin/lucid-turn\"]"));
    assert!(MEET_DOCKER.contains("trap 'stop=1; for p in $child $pause; do kill -TERM \"$p\" 2>/dev/null; done' TERM INT"));
}

// ---- the stub host ----

static N: AtomicUsize = AtomicUsize::new(0);

const FAKE_RELAY: &str = r##"#!/bin/bash
P="${LUCID_DEPLOY_PREFIX:-}"
echo "prog $*" >>"$STUB_LOG"
case "$1" in
--version) echo "lucid-relay $(cat "$STUB_DIR/version" 2>/dev/null || echo 0.2.0)"; exit 0 ;;
console) exit 0 ;;
esac
if [ "$1" = meet ]; then shift; state="$P/var/lib/lucid-meet"; else state="$P/var/lib/lucid-relay"; fi
case "$1 $2" in
"fleet status") echo "Relay fingerprint: 0a1b 2c3d 4e5f"; exit 0 ;;
"fleet leave") rm -f "$state/fleet.json"; [ -f "$STUB_DIR/leave-offline" ] && exit 1; exit 0 ;;
esac
if [ "$1" = enroll ]; then
	if [ -t 0 ]; then echo "enroll-stdin=tty" >>"$STUB_LOG"; fi
	m=none
	for f in "$P/opt/lucid-meet/.lucid-deploy" "$P/opt/lucid-relay/.lucid-deploy"; do
		if [ -f "$f" ]; then m="$(stat -c %a "$f") $(cat "$f")"; rm -f "$f"; fi
	done
	echo "marker=$m" >>"$STUB_LOG"
	prev=""
	for a in "$@"; do
		if [ "$prev" = --code-file ]; then rm -f "$a"; fi
		prev=$a
	done
	[ -f "$STUB_DIR/enroll-fail" ] && exit 1
	mkdir -p "$state"
	printf '{"v": 1, "fleetUrl": "%s"}\n' "$2" >"$state/fleet.json"
	printf 'HOST=relay.example.org\nTURN_HOST=turn.example.org\nCLIENTS=198.51.100.0/24\nPKI=console\n' >"$P/run/lucid-relay-deploy.env"
	exit 0
fi
exit 0
"##;

struct Host {
    root: PathBuf,
    stubs: PathBuf,
    dir: PathBuf,
    log: PathBuf,
    bash: String,
    setsid: String,
    path: String,
    prog_sha: String,
}

impl Host {
    /// A stub host, or None (with a note) when bash, flock or setsid is missing.
    fn new(nft: bool) -> Option<Host> {
        if !cfg!(unix) {
            return None;
        }
        let (Some(bash), Some(setsid), Some(_), Some(real_stat), Some(sha256sum)) = (which("bash"), which("setsid"), which("flock"), which("stat"), which("sha256sum")) else {
            eprintln!("bash, setsid, flock, stat or sha256sum not found: skipping the stub host");
            return None;
        };
        let base = std::env::temp_dir().join(format!("lucid-deploy-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("root");
        let stubs = base.join("bin");
        let dir = base.join("stub");
        for d in ["etc/default", "etc/systemd/system", "run/systemd/system", "opt", "var/lib", "usr/sbin"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::create_dir_all(&stubs).unwrap();
        std::fs::create_dir_all(dir.join("vol")).unwrap();
        std::fs::write(root.join("etc/os-release"), "ID=debian\nVERSION_ID=\"13\"\n").unwrap();
        std::fs::write(root.join("etc/default/coturn"), "#TURNSERVER_ENABLED=1\n").unwrap();
        let log = dir.join("log");
        std::fs::write(&log, "").unwrap();
        let s = |name: &str, body: &str| {
            let p = stubs.join(name);
            std::fs::write(&p, format!("#!/bin/bash\necho \"{name} $*\" >>\"$STUB_LOG\"\n{body}\n")).unwrap();
            chmod_x(&p);
        };
        s("id", "echo 0");
        s("uname", "echo x86_64");
        for n in ["chown", "useradd", "userdel", "apt-get", "journalctl"] {
            s(n, "exit 0");
        }
        s("getent", "exit 2");
        s("systemd-detect-virt", "echo none");
        s("df", "echo 'Filesystem 1024-blocks Used Available Capacity Mounted'; echo 'x 999999999 1 99999999 1% /'");
        s("ss", "cat \"$STUB_DIR/ss.txt\" 2>/dev/null; exit 0");
        s("ip", "echo '2: eth0    inet 203.0.113.5/24 brd 203.0.113.255 scope global eth0'; echo '2: eth0    inet6 2001:db8::5/64 scope global'");
        s(
            "systemctl",
            "case \"$1\" in\nrestart) [[ \"$*\" == *lucid-meet-relay* && -f \"$STUB_DIR/start-fail\" ]] && exit 1; exit 0 ;;\nis-active) [[ \"$*\" == *lucid-meet-relay* || ( \"$*\" == *ssh.socket* && -f \"$STUB_DIR/ssh-socket\" ) ]] && exit 0; exit 3 ;;\nshow) [ -f \"$STUB_DIR/ssh-socket\" ] && echo '[::]:2222 (Stream)'; exit 0 ;;\nis-failed) exit 1 ;;\nesac\nexit 0",
        );
        // Without the stub (R3-L4) the host looks as before `nftables` is installed: see the PATH below.
        if nft {
            s("nft", "if [ \"$1\" = -c ] && [ -f \"$STUB_DIR/nft-fail\" ]; then exit 1; fi\nif [ \"$1\" = list ]; then cat \"$STUB_DIR/nft.txt\" 2>/dev/null; fi\nexit 0");
        }
        s("stat", &format!("out=$({real_stat} \"$@\") || exit $?\necho \"$out\" | sed 's/^[0-9][0-9]* /0 /'"));
        s("curl", "while [ $# -gt 0 ]; do if [ \"$1\" = -o ]; then out=$2; fi; shift; done\ncp \"$STUB_DIR/fake-relay\" \"$out\"");
        s(
            "docker",
            "case \"$1\" in\nbuild) if [ -f \"${@: -1}/lucid-relay-run\" ]; then cp -R \"${@: -1}\" \"$STUB_DIR/built\"; fi; exit 0 ;;\nversion) exit 0 ;;\nimage) [ \"$2\" = inspect ] && echo sha256:1111; exit 0 ;;\nvolume) [ \"$2\" = inspect ] && exit 1; exit 0 ;;\ncompose) [[ \"$*\" == *fleet\\ status* ]] && { echo 'Relay fingerprint: 0a1b'; exit 0; }; [[ \"$*\" == *exec* ]] && exit 1; exit 0 ;;\nrun)\n  if [[ \"$*\" == *\" test -e \"* ]]; then exit 1; fi\n  if [[ \"$*\" == *\"cat > \"* ]]; then cat >\"$STUB_DIR/vol/$(basename \"${@: -1}\")\"; exit 0; fi\n  if [[ \"$*\" == *deploy.env ]]; then printf 'HOST=relay.example.org\\nTURN_HOST=turn.example.org\\nCLIENTS=\\nPKI=console\\n'; exit 0; fi\n  if [[ \"$*\" == *turn.secret ]]; then echo 00ff; exit 0; fi\n  exit 0 ;;\nesac\nexit 0",
        );
        // The stub host does not have a native executable. Exercise installer sequencing
        // here; deploy/test_meet_release.py checks real binaries and signatures separately.
        for d in ["etc/lucid-release", "usr/local/libexec", "var/cache/lucid-release/meet"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("etc/lucid-release/meet.sha256"), "a".repeat(64)).unwrap();
        std::fs::write(root.join("etc/lucid-release/trusted.pem"), "fixture").unwrap();
        std::fs::write(root.join("usr/local/libexec/lucid-relay-release.py"), r#"
import os, shutil, sys
from pathlib import Path
def option(key): return sys.argv[sys.argv.index(key) + 1]
if sys.argv[1] == 'preflight':
    if (Path(os.environ['STUB_DIR']) / 'invalid-preflight').exists():
        sys.exit('invalid release')
    sys.exit(0)
if sys.argv[1] == 'verify-image':
    sys.exit(0 if (Path(os.environ['STUB_DIR']) / 'built' / option('--pin') / 'lucid-relay').is_file() else 1)
store = Path(option('--out'))
link = store.parent / 'lucid-relay'
if sys.argv[1] == 'adopt':
    import hashlib
    sha = hashlib.sha256(link.read_bytes()).hexdigest()
    keep = store.parent / 'legacy' / sha / 'lucid-relay'
    keep.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(link, keep)
    print(sha)
    sys.exit(0)
if sys.argv[1] == 'restore':
    link.unlink()
    shutil.copyfile(store.parent / 'legacy' / option('--legacy') / 'lucid-relay', link)
    link.chmod(0o755)
    sys.exit(0)
if sys.argv[1] == 'current':
    print(link.resolve(strict=True).parent.name)
else:
    binary = store / option('--pin') / 'lucid-relay'
    if sys.argv[1] == 'activate':
        temp = store / 'new'
        temp.symlink_to(binary)
        temp.replace(link)
    elif (Path(os.environ['STUB_DIR']) / 'invalid-media').exists():
        sys.exit('invalid release')
    elif not binary.exists():
        binary.parent.mkdir(parents=True)
        shutil.copyfile(option('--binary'), binary)
        binary.chmod(0o755)
"#).unwrap();
        let fake = dir.join("fake-relay");
        std::fs::write(&fake, FAKE_RELAY).unwrap();
        chmod_x(&fake);
        let out = Command::new(sha256sum).arg(&fake).output().unwrap();
        let prog_sha = String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap().to_owned();
        let mut path = stubs.display().to_string();
        for p in std::env::var("PATH").unwrap_or_default().split(':') {
            // Without the nft stub, hide a real nft so the host looks as before `nftables` is installed.
            if !nft && Path::new(p).join("nft").exists() {
                continue;
            }
            path.push(':');
            path.push_str(p);
        }
        Some(Host { root, stubs, dir, log, bash, setsid, path, prog_sha })
    }

    fn served(&self, console: &str, version: &str) -> String {
        header(console, "sha256//AAAA=", version, "x86_64", &self.prog_sha, "standard", "en_0123456789abcdef")
    }

    /// A root-owned (as `stat` reports it) 0600 code file.
    fn code_file(&self) -> String {
        let p = self.dir.join("code.txt");
        std::fs::write(&p, "LCE1-NOT-A-REAL-CODE\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        p.display().to_string()
    }

    /// Run `header + body` as `curl ... | sudo bash -s -- <args>`, with no terminal. Returns (exit code, output, log of
    /// this run only).
    fn run(&self, head: &str, body: &str, args: &[&str]) -> (i32, String, String) {
        std::fs::write(&self.log, "").unwrap();
        let mut child = Command::new(&self.setsid)
            .arg("-w")
            .arg(&self.bash)
            .args(["-s", "--"])
            .args(args)
            .env("PATH", &self.path)
            .env("LUCID_DEPLOY_PREFIX", &self.root)
            .env("STUB_LOG", &self.log)
            .env("STUB_DIR", &self.dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), format!("{head}{body}").as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out.status.code().unwrap_or(-1), text, std::fs::read_to_string(&self.log).unwrap())
    }

    fn file(&self, p: &str) -> String {
        std::fs::read_to_string(self.root.join(p.trim_start_matches('/'))).unwrap_or_default()
    }
    fn has(&self, p: &str) -> bool {
        self.root.join(p.trim_start_matches('/')).exists()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.stubs.parent().unwrap());
    }
}

fn chmod_x(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    #[cfg(not(unix))]
    let _ = p;
}

const CONSOLE: &str = "https://console.example.org:8444";

#[test]
fn meet_linux_install_rerun_and_uninstall() {
    let Some(h) = Host::new(true) else { return };
    std::fs::write(h.dir.join("ss.txt"), "tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=1,fd=3))\nudp UNCONN 0 0 0.0.0.0%eth0:68 0.0.0.0:* users:((\"dhclient\",pid=2,fd=6))\n").unwrap();
    std::fs::write(h.dir.join("ssh-socket"), "").unwrap();

    // Install.
    let code = h.code_file();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &code, "--admins", "a@example.org"]);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("Done. Relay https://relay.example.org on TCP 443; TURN turn.example.org on UDP and TCP 3478"), "{out}");
    assert!(out.contains("Relay fingerprint: 0a1b 2c3d 4e5f"));
    assert!(out.contains("Firewall: SSH (22,2222) from any address; relay ports TCP 443, UDP and TCP 3478, TCP 5349, UDP 49160 to 49260; everything else closed."), "{out}");
    assert!(log.contains("apt-get -o Dpkg::Options::=--force-confold install -y --no-install-recommends ca-certificates curl nftables coturn openssl"));
    assert!(log.contains("curl -fsS --proto =https -k --pinnedpubkey sha256//AAAA= -o "));
    assert!(h.root.join("opt/lucid-meet/lucid-relay").is_symlink());
    assert!(log.contains(&format!("{CONSOLE}/fleet/v1/install/lucid-relay?e=en_0123456789abcdef")));
    assert!(log.contains("prog console seal-setup --role relay --service lucid-meet-relay --state /var/lib/lucid-meet"));
    let enroll = log.lines().find(|l| l.contains("prog meet enroll")).unwrap();
    assert!(enroll.contains(&format!("meet enroll {CONSOLE} --config /etc/lucid-meet/relay.json --deploy linux --profile standard --pki console --admins a@example.org --code-file {code}")), "{enroll}");
    assert!(!enroll.contains("--code "), "{enroll}");
    assert!(log.contains(&format!("marker=600 {{\"enrollment\": \"en_0123456789abcdef\", \"sha256\": \"{}\", \"at\": ", h.prog_sha)), "{log}");
    assert!(!h.has("/opt/lucid-meet/.lucid-deploy"), "the marker is gone after the run");
    assert!(!Path::new(&code).exists(), "the program deleted the code file");
    assert_eq!(h.file("/etc/lucid-meet/deployed-by"), "installed\n");
    assert!(!h.has("/etc/lucid-meet/profile.lock"));
    let turn = h.file("/etc/turnserver.conf");
    for r in DENIED {
        assert!(turn.contains(&format!("denied-peer-ip={r}\n")), "{r}");
    }
    assert!(turn.contains("allowed-peer-ip=203.0.113.5\n") && turn.contains("allowed-peer-ip=2001:db8::5\n"), "{turn}");
    assert!(turn.contains("realm=relay.example.org\n") && turn.contains("cert=/etc/coturn/lucid/turn.crt\n"));
    assert_eq!(h.file("/etc/lucid-meet/turn.secret").len(), 64);
    let fw = h.file("/etc/lucid-relay-firewall.nft");
    assert!(fw.contains("\t\ttcp dport { 22,2222 } accept\n") && fw.contains("iif lo ip daddr 127.0.0.0/8 accept"), "{fw}");
    assert!(h.file("/etc/systemd/system/lucid-relay-firewall.service").contains("PartOf=nftables.service"));
    assert!(h.file("/etc/systemd/system/lucid-meet-relay.service").contains("RestartPreventExitStatus=78"));
    assert!(h.file("/etc/default/coturn").contains("TURNSERVER_ENABLED=1"));

    // Rerun from the same console: no new enrollment, secrets kept.
    let secret = h.file("/etc/lucid-meet/turn.secret");
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("This relay already belongs to this Admin Console. Updated the program to 0.2.0 and restarted it."), "{out}");
    assert!(!log.contains("prog meet enroll") && !log.contains("curl -"), "{log}");
    assert_eq!(h.file("/etc/lucid-meet/turn.secret"), secret);

    // Rerun from another console: nothing changes.
    let (rc, out, log) = h.run(&h.served("https://other.example.org:8444", "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(out.contains(&format!("This relay belongs to another Admin Console ({CONSOLE}). Nothing was changed.")), "{out}");
    assert!(!log.contains("apt-get") && !log.contains("curl -"), "{log}");

    // A downgrade: nothing changes.
    std::fs::write(h.dir.join("version"), "0.3.0").unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(out.contains("This host runs version 0.3.0, newer than 0.2.0. Nothing was changed."), "{out}");
    assert!(!log.contains("apt-get"));
    std::fs::remove_file(h.dir.join("version")).unwrap();

    // Uninstall online, then the files kept and removed.
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["uninstall"]);
    assert_eq!(rc, 0, "{out}");
    assert!(log.contains("prog meet fleet leave --config /etc/lucid-meet/relay.json"));
    assert!(out.contains("The relay left the Admin Console.") && out.contains("Kept /etc/lucid-meet and /var/lib/lucid-meet; add --purge to delete them."), "{out}");
    assert!(!h.has("/opt/lucid-meet/lucid-relay") && !h.has("/etc/lucid-relay-firewall.nft") && !h.has("/etc/turnserver.conf"));
    assert!(h.has("/etc/lucid-meet/turn.secret"));
    assert!(h.file("/etc/default/coturn").contains("TURNSERVER_ENABLED=0"));
}

#[test]
fn meet_linux_failed_switch_restores_the_entire_previous_release_without_restarting_it() {
    let Some(h) = Host::new(true) else { return };
    let header = h.served(CONSOLE, "0.2.0");
    let (rc, out, _) = h.run(&header, MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}");
    let link = h.root.join("opt/lucid-meet/lucid-relay");
    let old = link.canonicalize().unwrap();
    std::fs::write(h.root.join("etc/lucid-release/meet.sha256"), "b".repeat(64)).unwrap();
    std::fs::write(h.dir.join("start-fail"), "").unwrap();
    let (rc, out, log) = h.run(&header, MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_ne!(rc, 0, "{out}");
    assert_eq!(link.canonicalize().unwrap(), old);
    assert!(log.contains("systemctl stop lucid-meet-relay"), "{log}");
    assert_eq!(log.matches("systemctl restart coturn lucid-meet-turn-cert.path lucid-meet-relay").count(), 1);
}

/// A program installed before signed releases (a regular file) is adopted: its verified copy is the restore point,
/// it serves as the program when it is the expected one (no download), and the signed release link replaces it.
#[test]
fn meet_linux_adopts_a_program_installed_before_signed_releases() {
    let Some(h) = Host::new(true) else { return };
    let prog = h.root.join("opt/lucid-meet/lucid-relay");
    std::fs::create_dir_all(prog.parent().unwrap()).unwrap();
    std::fs::copy(h.dir.join("fake-relay"), &prog).unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains(&format!("Adopting the relay program installed before signed releases (SHA-256 {})", h.prog_sha)), "{out}");
    assert!(prog.is_symlink() && !log.contains("curl -"), "{log}");
    assert!(h.root.join(format!("opt/lucid-meet/legacy/{}/lucid-relay", h.prog_sha)).is_file());
    assert!(h.file("/etc/systemd/system/lucid-meet-relay.service").contains("lucid-relay-release.py current --start "));
}

/// A failed first signed start puts the adopted program back in place of the release link.
#[test]
fn meet_linux_failed_first_signed_start_restores_the_adopted_program() {
    let Some(h) = Host::new(true) else { return };
    let prog = h.root.join("opt/lucid-meet/lucid-relay");
    std::fs::create_dir_all(prog.parent().unwrap()).unwrap();
    std::fs::copy(h.dir.join("fake-relay"), &prog).unwrap();
    std::fs::write(h.dir.join("start-fail"), "").unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_ne!(rc, 0, "{out}");
    assert!(log.contains("systemctl stop lucid-meet-relay"), "{log}");
    assert!(!prog.is_symlink() && std::fs::read(&prog).unwrap() == std::fs::read(h.dir.join("fake-relay")).unwrap(), "{log}");
}

/// A failure after the new unit file is written but before the full rollback is armed (the firewall step) puts the
/// adopted program's unit file back, or removes the one this run created, and leaves the running relay alone.
#[test]
fn meet_linux_failure_before_the_switch_restores_the_adopted_programs_unit_file() {
    for had_unit in [true, false] {
        let Some(h) = Host::new(true) else { return };
        let prog = h.root.join("opt/lucid-meet/lucid-relay");
        std::fs::create_dir_all(prog.parent().unwrap()).unwrap();
        std::fs::copy(h.dir.join("fake-relay"), &prog).unwrap();
        let unit = h.root.join("etc/systemd/system/lucid-meet-relay.service");
        std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
        if had_unit { std::fs::write(&unit, "[Service]\nExecStart=/opt/lucid-meet/lucid-relay meet\n").unwrap(); }
        std::fs::write(h.dir.join("nft-fail"), "").unwrap();
        let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
        assert_ne!(rc, 0, "{out}");
        if had_unit {
            assert_eq!(std::fs::read_to_string(&unit).unwrap(), "[Service]\nExecStart=/opt/lucid-meet/lucid-relay meet\n", "{log}");
        } else {
            assert!(!unit.exists(), "{log}");
        }
        assert!(!h.has("/etc/systemd/system/lucid-meet-relay.service.legacy"), "{log}");
        // The only stop is the enrollment's own (before step 10); the exit trap restores the unit without one.
        assert_eq!(log.matches("systemctl stop lucid-meet-relay").count(), 1, "{log}");
        assert!(out.contains("The relay unit file was put back as it was before this run.") && !out.contains("Relay stopped."), "{out}");
        assert!(log.trim_end().ends_with("systemctl daemon-reload"), "{log}");
        assert!(!prog.is_symlink(), "{log}");
    }
}

/// A Docker install from before signed releases (`lucid-relay-local:<version>`) is adopted, not refused; any other
/// recorded image still is.
#[test]
fn docker_adopts_an_image_installed_before_signed_releases() {
    let Some(h) = Host::new(true) else { return };
    let body = MEET_DOCKER.replace("@DEBIAN_DIGEST@", &format!("sha256:{}", "0".repeat(64)));
    let d = h.root.join("opt/lucid-relay-docker/meet");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("image"), "lucid-relay-local:0.99.7.9\n").unwrap();
    std::fs::write(d.join("deployed-by"), "installed\n").unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("Adopting the relay image installed before signed releases (lucid-relay-local:0.99.7.9)."), "{out}");
    assert_eq!(h.file("/opt/lucid-relay-docker/meet/image"), format!("lucid-relay-local:{}\n", "a".repeat(64)));
    std::fs::write(d.join("image"), "someone/else:latest\n").unwrap();
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(out.contains("Unmanaged image: validate a restore point first."), "{out}");
}

// Run just the input gate, including on Git Bash where there is no util-linux stub host.
#[test]
fn meet_release_inputs_refuse_missing_or_malformed_trust() {
    let Some(bash) = which("bash") else {
        eprintln!("bash not found: skipping the installer input gate");
        return;
    };
    for (name, body) in [("meet-linux", MEET_LINUX), ("meet-docker", MEET_DOCKER)] {
        let dir = std::env::temp_dir().join(format!("lucid-inputs-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir(&dir).unwrap();
        let gate = body.split_once("release_inputs() {").unwrap().1.split_once("\n\t}").unwrap().0;
        let script = r#"set -euo pipefail
pin_file=meet.sha256 verifier=release.py key=trusted.pem media=media profile=standard binary='kit/program file'
die() { echo "$1" >&2; exit 1; }
openssl() { exit 99; }
python3() {
    [[ $1 == -I && $2 == release.py && $3 == preflight && $4 == --key && $5 == trusted.pem &&
       $6 == --profile && $7 == standard && $8 == --pin && $9 == "$expected" &&
       ${10} == --media && ${11} == media && ${12} == --binary && ${13} == "$binary" && -f approved ]]
}
release_inputs() {GATE
}
refuse() {
    local message
    if message=$(release_inputs 2>&1); then echo "accepted $1" >&2; exit 1; fi
    [[ $message == *"$1"* ]] || { echo "expected $1, got $message" >&2; exit 1; }
}
expected=$(printf '%064d' 1)
refuse 'approved inventory SHA-256 at meet.sha256'
for value in '' abc "$expected"$'\n\n' "${expected}f"; do
    printf %s "$value" >meet.sha256
    refuse '64 lowercase hex digits'
done
printf '%s\0' "$expected" >meet.sha256
refuse '64 lowercase hex digits'
printf '%s\n' "$expected" >meet.sha256
: >release.py
refuse 'trusted release verifier'
echo fixture >release.py
refuse 'trusted public key'
echo fixture >trusted.pem
refuse 'signed release media'
mkdir media
refuse 'matching trusted verifier'
: >approved
release_inputs
[[ $pin == "$expected" ]]
printf %s "$expected" >meet.sha256
release_inputs
[[ $pin == "$expected" ]]
"#.replace("GATE", gate);
        let out = Command::new(&bash).args(["--noprofile", "--norc", "-c", &script]).env_remove("BASH_ENV").current_dir(&dir).output().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(out.status.success(), "{name}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn meet_release_preflight_failure_keeps_the_host_untouched() {
    let Some(h) = Host::new(true) else { return };
    std::fs::write(h.dir.join("invalid-preflight"), "").unwrap();
    let code = h.code_file();
    let pin_file = h.root.join("etc/lucid-release/meet.sha256");
    for body in [MEET_LINUX.to_owned(), MEET_DOCKER.replace("@DEBIAN_DIGEST@", &format!("sha256:{}", "0".repeat(64)))] {
        std::fs::remove_file(&pin_file).unwrap();
        let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--code-file", &code]);
        assert_eq!(rc, 1, "{out}");
        assert!(out.contains("approved inventory SHA-256") && out.contains("meet.sha256"), "{out}");
        assert!(!log.contains("curl -") && !log.contains("apt-get") && !log.contains("docker build"), "{log}");
        std::fs::write(&pin_file, "a".repeat(64)).unwrap();
        let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--code-file", &code]);
        assert_eq!(rc, 1, "{out}");
        assert!(out.contains("invalid release") && out.contains("matching trusted verifier"), "{out}");
        assert_eq!(std::fs::read_to_string(&code).unwrap(), "LCE1-NOT-A-REAL-CODE\n");
        assert!(!h.has("/etc/lucid-meet") && !h.has("/opt/lucid-meet") && !h.has("/opt/lucid-relay-docker/meet"));
        for action in ["apt-get", "useradd", "curl -", "prog ", "docker build", "docker run", "meet enroll"] {
            assert!(!log.contains(action), "{log}");
        }
    }
}

#[test]
fn meet_install_refused_media_never_runs_the_candidate_or_consumes_the_code() {
    let Some(h) = Host::new(true) else { return };
    std::fs::write(h.dir.join("invalid-media"), "").unwrap();
    let code = h.code_file();
    for body in [MEET_LINUX.to_owned(), MEET_DOCKER.replace("@DEBIAN_DIGEST@", &format!("sha256:{}", "0".repeat(64)))] {
        let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--code-file", &code]);
        assert_ne!(rc, 0, "{out}");
        assert!(out.contains("invalid release"), "{out}");
        assert!(Path::new(&code).is_file() && !h.has("/opt/lucid-meet/lucid-relay"));
        assert!(!log.contains("prog ") && !log.contains("docker build") && !log.contains("meet enroll"), "{log}");
    }
}

#[test]
fn meet_linux_offline_uninstall_and_rerun_after_a_firewall_failure() {
    let Some(h) = Host::new(true) else { return };
    // The install stops at the firewall step, after the enrollment.
    std::fs::write(h.dir.join("nft-fail"), "").unwrap();
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file(), "--admins", "a@example.org"]);
    assert_ne!(rc, 0, "{out}");
    assert_eq!(h.file("/etc/lucid-meet/deployed-by"), "installing\n");
    assert!(!h.has("/opt/lucid-meet/.lucid-deploy"));
    // The rerun finishes without a new code.
    std::fs::remove_file(h.dir.join("nft-fail")).unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}");
    assert!(!log.contains("prog meet enroll"));
    assert!(out.contains("Updated the program to 0.2.0"), "{out}");
    assert_eq!(h.file("/etc/lucid-meet/deployed-by"), "installed\n");
    // Offline uninstall: the program's own script (empty header), console not reached.
    std::fs::write(h.dir.join("leave-offline"), "").unwrap();
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["uninstall", "--purge"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("The console was not reached; the relay removed its link here. Remove it in the Admin Console too."), "{out}");
    assert!(!h.has("/etc/lucid-meet") && !h.has("/var/lib/lucid-meet") && !h.has("/opt/lucid-meet"));
}

#[test]
fn meet_linux_refusals_before_any_change() {
    let Some(h) = Host::new(true) else { return };
    // Other listeners stop the run before any change, and the code stays unused.
    std::fs::write(h.dir.join("ss.txt"), "tcp LISTEN 0 128 0.0.0.0:8080 0.0.0.0:* users:((\"nginx\",pid=9,fd=3))\ntcp LISTEN 0 128 127.0.0.1:5432 0.0.0.0:* users:((\"postgres\",pid=8,fd=3))\n").unwrap();
    let code = h.code_file();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &code]);
    assert_eq!(rc, 1);
    assert!(out.contains("Other services listen on this host: nginx (tcp 8080). The firewall would close them."), "{out}");
    assert!(!log.contains("apt-get") && !log.contains("curl -") && !log.contains("prog "), "{log}");
    assert!(Path::new(&code).exists() && !h.has("/etc/lucid-meet") && !h.has("/opt/lucid-meet/lucid-relay"));
    // A port in use.
    std::fs::write(h.dir.join("ss.txt"), "tcp LISTEN 0 128 0.0.0.0:443 0.0.0.0:* users:((\"nginx\",pid=9,fd=3))\n").unwrap();
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &code]);
    assert_eq!(rc, 1);
    assert!(out.contains("Port 443 is already in use by nginx. Free it and run the command again."), "{out}");
    std::fs::remove_file(h.dir.join("ss.txt")).unwrap();
    // No terminal and no code file.
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &[]);
    assert_eq!(rc, 1);
    assert!(out.contains("No terminal to read the enrollment code from."), "{out}");
    // Unknown arguments, and a code option that does not exist.
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code", "LCE1-X"]);
    assert_eq!(rc, 1);
    assert!(out.starts_with("Usage: install (the default) or uninstall [--purge]."), "{out}");
    // A served header refuses another profile.
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--profile", "high", "--code-file", &code]);
    assert_eq!(rc, 1);
    assert!(out.contains("This console serves Standard relays only."), "{out}");
    // A hand-installed relay.
    std::fs::create_dir_all(h.root.join("etc/lucid-meet")).unwrap();
    std::fs::write(h.root.join("etc/lucid-meet/relay.json"), "{}").unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &code]);
    assert_eq!(rc, 1);
    assert!(out.contains("This host already runs a relay that was installed by hand."), "{out}");
    assert!(!log.contains("apt-get"));
    // A second concurrent run.
    std::fs::remove_file(h.root.join("etc/lucid-meet/relay.json")).unwrap();
    let lock = h.root.join("run/lucid-relay-deploy.lock");
    let mut holder = Command::new("flock").arg(&lock).args(["sleep", "10"]).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    let (rc, out, _) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_LINUX, &["--code-file", &code]);
    let _ = holder.kill();
    let _ = holder.wait();
    assert_eq!(rc, 1);
    assert!(out.contains("Another run of this installer is in progress. Wait for it to finish."), "{out}");
}

#[test]
fn meet_linux_other_firewall_without_nft_denies_self_peers() {
    let Some(h) = Host::new(false) else { return };
    let legacy = h.stubs.join("iptables-legacy-save");
    std::fs::write(&legacy, "#!/bin/bash\necho '*filter'\necho ':INPUT ACCEPT [0:0]'\necho '-A INPUT -p tcp --dport 22 -j ACCEPT'\necho COMMIT\n").unwrap();
    chmod_x(&legacy);
    let (rc, out, log) = h.run(
        &h.served(CONSOLE, "0.2.0"),
        MEET_LINUX,
        &["--code-file", &h.code_file(), "--external-ip", "198.51.100.7/10.0.0.7", "--allow-peer", "10.1.0.0/16", "--allow-peer", "2001:db8:1::/48"],
    );
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("This host already has a firewall (iptables-legacy). Open these ports in it: TCP 443, UDP and TCP 3478, TCP 5349, UDP 49160 to 49260."), "{out}");
    assert!(out.contains("fail until you open UDP 49160 to 49260 toward 203.0.113.5, 2001:db8::5, 198.51.100.7, 10.0.0.7 in your firewall"), "{out}");
    assert!(!h.has("/etc/lucid-relay-firewall.nft"));
    let turn = h.file("/etc/turnserver.conf");
    // The order: the denied ranges, one range per --allow-peer, then the host's own addresses (ip order, then the
    // public and private parts of --external-ip). No `no-loopback-peers`: coturn 4.6 refuses it.
    let peers: Vec<&str> = turn.lines().filter(|l| l.contains("-peer") || l.starts_with("no-loopback")).collect();
    let mut want: Vec<String> = DENIED.iter().map(|r| format!("denied-peer-ip={r}")).collect();
    want.push("allowed-peer-ip=10.1.0.0-10.1.255.255".into());
    want.push("allowed-peer-ip=2001:db8:1::-2001:db8:1:ffff:ffff:ffff:ffff:ffff".into());
    for a in ["203.0.113.5", "2001:db8::5", "198.51.100.7", "10.0.0.7"] {
        want.push(format!("denied-peer-ip={a}"));
    }
    assert_eq!(peers.iter().filter(|l| !l.starts_with("no-multicast")).copied().collect::<Vec<_>>(), want, "{turn}");
    assert!(turn.contains("external-ip=198.51.100.7/10.0.0.7\n"), "{turn}");
}

#[test]
fn high_from_release_media_writes_the_lock_and_only_purge_removes_it() {
    let Some(h) = Host::new(true) else { return };
    let bin = h.dir.join("fake-relay").display().to_string();
    let args = ["--profile", "high", "--binary", &bin, "--console", CONSOLE, "--pins", "sha256//AAAA="];
    let code = h.code_file();
    let mut all: Vec<&str> = args.to_vec();
    all.extend(["--code-file", &code, "--host", "relay.example.org", "--turn-host", "turn.example.org", "--admins", "a@example.org"]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &all);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains(&format!("Relay program SHA-256: {}. It must match your release notes.", h.prog_sha)));
    assert!(log.contains("marker=none"), "no marker with an empty header or --binary: {log}");
    assert!(!log.contains("curl -"));
    assert_eq!(h.file("/etc/lucid-meet/profile.lock"), "high\n");
    assert!(log.contains("--profile high"));
    // A Standard run on the locked host stops before any change.
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &["--profile", "standard", "--binary", &bin, "--console", CONSOLE, "--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(out.contains("This host was installed with the high profile. Uninstall with --purge to change it."), "{out}");
    assert!(!log.contains("apt-get"));
    // Uninstall keeps the lock; --purge removes it.
    let (rc, _, _) = h.run(&empty_header(), MEET_LINUX, &["uninstall"]);
    assert_eq!(rc, 0);
    assert!(h.has("/etc/lucid-meet/profile.lock"));
    let (rc, _, _) = h.run(&empty_header(), MEET_LINUX, &["uninstall", "--purge"]);
    assert_eq!(rc, 0);
    assert!(!h.has("/etc/lucid-meet/profile.lock"));
    // An empty header without --binary.
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--profile", "high", "--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --binary <path> with the verified lucid-relay from your release media."), "{out}");
}

#[test]
fn spokes_linux_install_and_firewall() {
    let Some(h) = Host::new(true) else { return };
    if which("openssl").is_none() {
        eprintln!("openssl not found: skipping the Remote Spokes stub run");
        return;
    }
    std::fs::write(h.dir.join("ss.txt"), "tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=1,fd=3))\n").unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), SPOKES_LINUX, &["--code-file", &h.code_file(), "--ssh-from", "192.0.2.0/24"]);
    assert_eq!(rc, 0, "{out}\n{log}");
    let enroll = log.lines().find(|l| l.starts_with("prog enroll")).unwrap();
    assert!(enroll.contains(&format!("prog enroll {CONSOLE} --state /var/lib/lucid-relay --deploy linux --profile standard --code-file")), "{enroll}");
    assert!(log.contains("marker=600 "), "{log}");
    assert!(!h.has("/opt/lucid-relay/.lucid-deploy"));
    assert!(out.contains("Done. Relay https://relay.example.org:8443. Add this entry to your hubs' relay directory:"), "{out}");
    let fw = h.file("/etc/lucid-relay-firewall.nft");
    assert!(fw.contains("ip saddr 192.0.2.0/24 tcp dport { 22 } accept") && fw.contains("ip saddr { 198.51.100.0/24 } tcp dport 8443 accept"), "{fw}");
    let unit = h.file("/etc/systemd/system/lucid-relay.service");
    assert!(unit.contains("--console-profile standard") && unit.contains("RestartPreventExitStatus=78"));
    assert!(h.has("/etc/lucid-relay/tls/relay.key"));
    assert!(!log.contains("coturn"));
}

// ---- SC-1 2.5 node roles ----

const NODE_CODE: &str = "lj1-0123456789abcdef0123456789abcdef";
const RELAY_NODES: &str = "https://relay.example.org:8445";

/// A stub host for the node roles: `curl` answers the nodes port's join with `answer.json` (status in `status`, 200
/// without; before that one line `<status> <body>` of `join-busy` a join, first line first), its nonce with
/// `nonce.json` (status in `nonce-status`), the Azure IMDS attested document with `attested.json`, EC2's IMDSv2
/// (session token, `aws-document.json`, `aws-rsa2048`, the instance profile `lucid-node` and `aws-credentials.json`)
/// and the Compute Engine identity token with `gcp-identity.jwt`, and keeps each body it sent to the nodes port in
/// `sent-join` and `sent-nonce`; `sleep` only logs; a pinned LiveKit is already installed, and a TLS pair and a CA
/// file lie in the stub folder. None (with a note) without jq or openssl.
fn node_host() -> Option<Host> {
    let h = Host::new(true)?;
    if which("jq").is_none() || which("openssl").is_none() {
        eprintln!("jq or openssl not found: skipping the node role stub runs");
        return None;
    }
    let curl = h.stubs.join("curl");
    std::fs::write(
        &curl,
        "#!/bin/bash\necho \"curl $*\" >>\"$STUB_LOG\"\nout=\"\"; url=\"\"; data=\"\"\nwhile [ $# -gt 0 ]; do case \"$1\" in -o) out=$2; shift ;; --data-binary) data=$2; shift ;; https://*|http://*) url=$1 ;; esac; shift; done\ncase \"$url\" in\n*/v1/nodes/join|*/v1/nodes/nonce) case \"$data\" in @-) ;; @*) cp \"${data#@}\" \"$STUB_DIR/sent-$(basename \"$url\")\" ;; esac ;;\nesac\ncase \"$url\" in\n*/v1/nodes/join) if [ -s \"$STUB_DIR/join-busy\" ]; then l=$(head -n 1 \"$STUB_DIR/join-busy\"); sed -i 1d \"$STUB_DIR/join-busy\"; printf '%s' \"${l#* }\" >\"$out\"; printf '%s' \"${l%% *}\"; else cp \"$STUB_DIR/answer.json\" \"$out\"; cat \"$STUB_DIR/status\" 2>/dev/null || printf 200; fi ;;\n*/v1/nodes/nonce) cp \"$STUB_DIR/nonce.json\" \"$out\"; cat \"$STUB_DIR/nonce-status\" 2>/dev/null || printf 200 ;;\nhttp://169.254.169.254/metadata/attested/document*) cp \"$STUB_DIR/attested.json\" \"$out\"; printf 200 ;;\nhttp://169.254.169.254/latest/api/token) printf imds-session-token >\"$out\"; printf 200 ;;\nhttp://169.254.169.254/latest/dynamic/instance-identity/document) cp \"$STUB_DIR/aws-document.json\" \"$out\"; printf 200 ;;\nhttp://169.254.169.254/latest/dynamic/instance-identity/rsa2048) cp \"$STUB_DIR/aws-rsa2048\" \"$out\"; printf 200 ;;\nhttp://169.254.169.254/latest/meta-data/iam/security-credentials/) printf 'lucid-node\\n' >\"$out\"; printf 200 ;;\nhttp://169.254.169.254/latest/meta-data/iam/security-credentials/lucid-node) cp \"$STUB_DIR/aws-credentials.json\" \"$out\"; printf 200 ;;\nhttp://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/identity) cp \"$STUB_DIR/gcp-identity.jwt\" \"$out\"; printf 200 ;;\n*) exit 7 ;;\nesac\n",
    )
    .unwrap();
    chmod_x(&curl);
    let sleep = h.stubs.join("sleep");
    std::fs::write(&sleep, "#!/bin/bash\necho \"sleep $*\" >>\"$STUB_LOG\"\n").unwrap();
    chmod_x(&sleep);
    std::fs::create_dir_all(h.root.join("usr/local/bin")).unwrap();
    let lk = h.root.join("usr/local/bin/livekit-server");
    std::fs::write(&lk, "#!/bin/bash\necho 'livekit-server version 1.13.11'\n").unwrap();
    chmod_x(&lk);
    for (name, text) in [("tls.crt", "-----BEGIN CERTIFICATE-----\nTLS\n-----END CERTIFICATE-----\n"), ("tls.key", "KEY\n"), ("ca.crt", "-----BEGIN CERTIFICATE-----\nCA\n-----END CERTIFICATE-----\n"), ("redis.pw", "0123456789abcdef0123\n")] {
        std::fs::write(h.dir.join(name), text).unwrap();
    }
    Some(h)
}

fn node_answer(h: &Host, role: &str) {
    let extra = if role == "media" {
        r#""media": {"redis": {"address": "10.0.0.5:6379", "password": "pw1"}, "api_key": "key1", "api_secret": "secret1", "max_participants": 100}"#
    } else {
        r#""turn": {"secret": "0123456789abcdef"}"#
    };
    let answer = format!(r#"{{"ok": true, "node": "nd-0a1b2c3d4e5f", "role": "{role}", "region": "us-east", "state": "joining", "cert_pem": "-----BEGIN CERTIFICATE-----\nNODE\n-----END CERTIFICATE-----\n", "chain_pem": "", "health_every": 15, {extra}}}"#);
    std::fs::write(h.dir.join("answer.json"), answer).unwrap();
}

#[test]
fn meet_linux_media_node_joins_its_region_and_runs_livekit_with_the_agent() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "media");
    let (tls_crt, tls_key, ca) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string());
    let base = ["--role", "media", "--region", "us-east", "--host", "media1.example.org", "--external-ip", "198.51.100.9", "--tls-cert", &tls_crt, "--tls-key", &tls_key];
    let mut args: Vec<&str> = base.to_vec();
    args.extend(["--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("Node nd-0a1b2c3d4e5f joined region us-east as a media node"), "{out}");
    assert!(out.contains("Done. Media node wss://media1.example.org:7443 in region us-east."), "{out}");
    let join = log.lines().find(|l| l.contains("/v1/nodes/join")).unwrap();
    assert!(join.contains(&format!("--cacert {}/etc/lucid-node/ca.crt", h.root.display())) && join.contains("--proto =https"), "{join}");
    assert!(!log.contains(NODE_CODE), "the code never travels in an argument");
    assert!(log.contains("apt-get -o Dpkg::Options::=--force-confold install -y --no-install-recommends ca-certificates curl jq openssl caddy"), "{log}");
    assert!(!log.contains("github.com"), "the pinned LiveKit is already there");
    let yaml = h.file("/etc/livekit/livekit.yaml");
    for l in ["  address: 10.0.0.5:6379\n", "  password: pw1\n", "  key1: secret1\n", "  max_participants: 100\n", "region: us-east\n", "  kind: sysload\n", "  sort_by: rooms\n", "  node_ip: 198.51.100.9\n", "prometheus_port: 6789\n", "bind_addresses: [\"127.0.0.1\"]\n"] {
        assert!(yaml.contains(l), "{l}: {yaml}");
    }
    assert!(h.file("/etc/systemd/system/livekit.service").contains("Restart=on-failure"));
    assert!(h.file("/etc/caddy/Caddyfile").contains("media1.example.org:7443 {"));
    // Caddy runs as caddy: its certificate folder is root:caddy 0750 though the installer runs under umask 077
    assert!(log.contains(&format!("chown root:caddy {}/etc/caddy/lucid-sfu\n", h.root.display())), "{log}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(h.root.join("etc/caddy/lucid-sfu")).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o750, "the Caddy certificate folder");
    }
    let node: serde_json::Value = serde_json::from_str(&h.file("/etc/lucid-node/node.json")).unwrap();
    assert_eq!(node, serde_json::json!({"relay": RELAY_NODES, "role": "media", "region": "us-east", "node": "nd-0a1b2c3d4e5f", "service": "livekit", "control": "systemd"}));
    assert!(h.file("/etc/lucid-node/node.crt").contains("NODE") && h.has("/etc/lucid-node/node.key"));
    let agent = h.file("/opt/lucid-node/lucid-node-agent");
    assert!(agent.contains("/v1/nodes/health") && agent.contains("systemctl kill --signal=SIGTERM") && agent.contains("/v1/nodes/renew"));
    assert!(h.file("/etc/systemd/system/lucid-node-agent.timer").contains("OnUnitActiveSec=15s"));
    assert!(log.contains("systemctl enable livekit caddy lucid-node-agent.timer"), "{log}");

    // the join file carries the relay, the CA and the region
    let file = h.dir.join("join.json");
    std::fs::write(&file, serde_json::json!({"v": 1, "relay": RELAY_NODES, "role": "media", "region": "us-east", "code": NODE_CODE, "expires": 1, "ca_pem": "-----BEGIN CERTIFICATE-----\nCA\n-----END CERTIFICATE-----\n"}).to_string()).unwrap();
    let file = file.display().to_string();
    let args: Vec<&str> = ["--role", "media", "--host", "media1.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", &file].to_vec();
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 0, "{out}");
    // refusals: the file for another role or region, a code without the relay, no TLS pair, no join, the relay's own
    let other = ["--role", "turn", "--region", "us-east", "--host", "t.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", &file];
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &other);
    assert_eq!(rc, 1);
    assert!(out.contains("The join file is not one from the Admin Console, or it is for another role or region."), "{out}");
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "media", "--region", "eu-west", "--host", "m.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", &file]);
    assert_eq!(rc, 1);
    assert!(out.contains("The join file is not one from the Admin Console"), "{out}");
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "media", "--region", "us-east", "--host", "m.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", NODE_CODE]);
    assert_eq!(rc, 1);
    assert!(out.contains("With a join code, also pass --relay"), "{out}");
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &["--role", "media", "--region", "us-east", "--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --host <this node's DNS name> and --tls-cert and --tls-key"), "{out}");
    assert!(!log.contains("apt-get"));
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "media", "--region", "us-east"]);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --join with the join code or the join file"), "{out}");
    std::fs::write(h.dir.join("answer.json"), r#"{"error": "this join code was already used"}"#).unwrap();
    std::fs::write(h.dir.join("status"), "403").unwrap();
    let mut args: Vec<&str> = base.to_vec();
    args.extend(["--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 1);
    assert!(out.contains("The relay did not take this node (HTTP 403): this join code was already used. Nothing was started."), "{out}");
    assert!(!log.contains("systemctl enable"));
    // a relay takes no node options; --role relay with a join is a usage error
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "relay", "--join", NODE_CODE]);
    assert_eq!(rc, 1);
    assert!(out.starts_with("Usage: install (the default) or uninstall [--purge]."), "{out}");
    // uninstall
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &["--role", "media", "uninstall"]);
    assert_eq!(rc, 0, "{out}");
    assert!(log.contains("systemctl disable --now lucid-node-agent.timer") && log.contains("systemctl disable --now livekit.service"), "{log}");
    assert!(!h.has("/etc/livekit/livekit.yaml") && !h.has("/opt/lucid-node/lucid-node-agent"));
}

#[test]
fn meet_linux_media_node_joins_by_azure_attestation() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "media");
    // the region's managed Redis takes TLS only (SC-1d P26)
    let mut answer: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("answer.json")).unwrap()).unwrap();
    answer["media"]["redis"] = serde_json::json!({"address": "lucid-us-east-redis-abc.eastus.redis.azure.net:10000", "password": "pw1", "tls": true});
    std::fs::write(h.dir.join("answer.json"), answer.to_string()).unwrap();
    std::fs::write(h.dir.join("nonce.json"), r#"{"ok": true, "nonce": "0123456789", "expires": 1764547500}"#).unwrap();
    std::fs::write(h.dir.join("attested.json"), r#"{"encoding": "pkcs7", "signature": "MIAGCSqGSIb3DQEHAqCAMIAC+/9="}"#).unwrap();
    let (tls_crt, tls_key, ca) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string());
    let base = ["--role", "media", "--region", "us-east", "--host", "media1.example.org", "--external-ip", "198.51.100.9/10.1.0.4", "--tls-cert", &tls_crt, "--tls-key", &tls_key];
    let mut args: Vec<&str> = base.to_vec();
    args.extend(["--attest", "azure", "--relay", RELAY_NODES, "--ca", &ca]);
    // the relay refuses for now only (Azure shows the instance updating; the cloud did not answer): asked again with a
    // new nonce each time
    std::fs::write(h.dir.join("join-busy"), "403 {\"error\": \"this instance is not running\"}\n503 {\"error\": \"the instance cannot be looked up in Azure (timeout); try again\"}\n").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 0, "{out}\n{log}");
    let count = |log: &str, what: &str| log.lines().filter(|l| l.contains(what)).count();
    assert_eq!((count(&log, "/v1/nodes/nonce"), count(&log, "/metadata/attested/document"), count(&log, "/v1/nodes/join"), count(&log, "sleep 15")), (3, 3, 3, 2), "{log}");
    assert!(out.contains("The relay did not take this node yet (HTTP 403): this instance is not running. Trying again in 15 s (try 1 of 10)."), "{out}");
    assert!(out.contains("The relay did not take this node yet (HTTP 503): the instance cannot be looked up in Azure (timeout); try again. Trying again in 15 s (try 2 of 10)."), "{out}");
    assert!(out.contains("Node nd-0a1b2c3d4e5f joined region us-east as a media node"), "{out}");
    let cacert = format!("--cacert {}/etc/lucid-node/ca.crt", h.root.display());
    let nonce_call = log.lines().find(|l| l.contains("/v1/nodes/nonce")).unwrap();
    assert!(nonce_call.contains(&cacert) && nonce_call.contains("--proto =https"), "{nonce_call}");
    let imds = log.lines().find(|l| l.contains("169.254.169.254")).unwrap();
    assert!(imds.contains("-H Metadata: true") && imds.contains("/metadata/attested/document?api-version=2020-09-01&nonce=0123456789"), "{imds}");
    let order: Vec<usize> = ["/v1/nodes/nonce", "169.254.169.254", "/v1/nodes/join"].iter().map(|u| log.find(u).unwrap()).collect();
    assert!(order[0] < order[1] && order[1] < order[2], "{log}");
    // the nonce is bound to the SubjectPublicKeyInfo of the key in the CSR
    let asked: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-nonce")).unwrap()).unwrap();
    let key = h.root.join("etc/lucid-node/node.key").display().to_string();
    let spki = Command::new(&h.bash).args(["-c", &format!("openssl pkey -in '{key}' -pubout -outform DER | sha256sum")]).output().unwrap();
    let spki = String::from_utf8_lossy(&spki.stdout).split_whitespace().next().unwrap().to_owned();
    assert_eq!(asked, serde_json::json!({"role": "media", "region": "us-east", "spki_sha256": spki}));
    let sent: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-join")).unwrap()).unwrap();
    assert_eq!(sent["attestation"], serde_json::json!({"provider": "azure", "nonce": "0123456789", "document": "MIAGCSqGSIb3DQEHAqCAMIAC+/9="}));
    assert_eq!((sent["role"].as_str(), sent["region"].as_str(), sent["address"].as_str()), (Some("media"), Some("us-east"), Some("wss://media1.example.org:7443")));
    assert!(sent["csr_pem"].as_str().unwrap().starts_with("-----BEGIN CERTIFICATE REQUEST-----") && sent.get("code").is_none(), "{sent}");
    // then exactly as after a code join
    let yaml = h.file("/etc/livekit/livekit.yaml");
    for l in ["  address: lucid-us-east-redis-abc.eastus.redis.azure.net:10000\n", "  use_tls: true\n", "  node_ip: 198.51.100.9\n"] {
        assert!(yaml.contains(l), "{l}: {yaml}");
    }
    let node: serde_json::Value = serde_json::from_str(&h.file("/etc/lucid-node/node.json")).unwrap();
    assert_eq!(node, serde_json::json!({"relay": RELAY_NODES, "role": "media", "region": "us-east", "node": "nd-0a1b2c3d4e5f", "service": "livekit", "control": "systemd"}));
    assert!(log.contains("systemctl enable livekit caddy lucid-node-agent.timer"), "{log}");

    // the retries are bounded: 10 tries, then the refusal stands
    std::fs::write(h.dir.join("join-busy"), "403 {\"error\": \"this instance is not running\"}\n".repeat(10)).unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 1);
    assert_eq!((count(&log, "/v1/nodes/nonce"), count(&log, "/v1/nodes/join"), count(&log, "sleep 15")), (10, 10, 9), "{log}");
    assert!(out.contains("The relay did not take this node (HTTP 403): this instance is not running. Nothing was started."), "{out}");
    assert!(!log.contains("systemctl enable"), "{log}");
    // any other refusal is final at once
    std::fs::write(h.dir.join("join-busy"), "403 {\"error\": \"this instance has already joined\"}\n").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 1);
    assert_eq!((count(&log, "/v1/nodes/join"), count(&log, "sleep")), (1, 0), "{log}");
    assert!(out.contains("The relay did not take this node (HTTP 403): this instance has already joined. Nothing was started."), "{out}");

    // refusals: --join with --attest, an unknown provider, no relay, a refused nonce; redis and relay take no --attest
    let mut both: Vec<&str> = base.to_vec();
    both.extend(["--attest", "azure", "--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &both);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --join or --attest, not both"), "{out}");
    assert!(!log.contains("apt-get"));
    let mut other: Vec<&str> = base.to_vec();
    other.extend(["--attest", "oracle", "--relay", RELAY_NODES, "--ca", &ca]);
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &other);
    assert_eq!(rc, 1);
    assert!(out.contains("Unknown --attest provider oracle: this installer attests Azure, AWS and Google Cloud instances (--attest azure, aws or gcp)."), "{out}");
    let mut alone: Vec<&str> = base.to_vec();
    alone.extend(["--attest", "azure"]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &alone);
    assert_eq!(rc, 1);
    assert!(out.contains("With --attest azure, also pass --relay"), "{out}");
    assert!(!log.contains("/v1/nodes/"), "{log}");
    std::fs::write(h.dir.join("nonce.json"), r#"{"error": "this scale set is not in the capacity policy"}"#).unwrap();
    std::fs::write(h.dir.join("nonce-status"), "403").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &args);
    assert_eq!(rc, 1);
    assert!(out.contains("The relay gave this node no join nonce (HTTP 403): this scale set is not in the capacity policy. Nothing was started."), "{out}");
    assert!(!log.contains("169.254.169.254") && !log.contains("/v1/nodes/join") && !log.contains("systemctl enable"), "{log}");
    for bad in [["--role", "redis", "--region", "us-east", "--attest", "azure"], ["--role", "relay", "--region", "us-east", "--attest", "azure"]] {
        let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &bad);
        assert_eq!(rc, 1);
        assert!(out.starts_with("Usage: install (the default) or uninstall [--purge]."), "{out}");
    }
}

#[test]
fn meet_linux_turn_and_redis_nodes() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "turn");
    let (tls_crt, tls_key, ca, pw) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string(), h.dir.join("redis.pw").display().to_string());
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &["--role", "turn", "--region", "us-east", "--host", "turn1.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("Done. TURN node turn1.example.org in region us-east."), "{out}");
    let turn = h.file("/etc/turnserver.conf");
    assert!(turn.contains("static-auth-secret=0123456789abcdef\n") && turn.contains("realm=turn1.example.org\n") && turn.contains("use-auth-secret\n"), "{turn}");
    assert!(turn.contains("denied-peer-ip=203.0.113.5\n"), "no firewall here: the host's own addresses are denied");
    let node: serde_json::Value = serde_json::from_str(&h.file("/etc/lucid-node/node.json")).unwrap();
    assert_eq!((node["role"].as_str(), node["service"].as_str()), (Some("turn"), Some("coturn")));
    assert!(log.contains("systemctl enable coturn lucid-node-agent.timer"), "{log}");
    assert!(!h.has("/etc/livekit/livekit.yaml"));

    // redis: the first host, then a replica; Sentinel's file written once
    std::fs::create_dir_all(h.root.join("etc/redis")).unwrap();
    std::fs::write(h.root.join("etc/redis/redis.conf"), "port 6379\n").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &["--role", "redis", "--region", "us-east", "--external-ip", "10.0.0.5", "--password-file", &pw]);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(log.contains("install -y --no-install-recommends redis-server redis-sentinel"), "{log}");
    let conf = h.file("/etc/redis/lucid.conf");
    assert!(conf.contains("requirepass 0123456789abcdef0123\n") && conf.contains("bind 127.0.0.1 10.0.0.5\n") && !conf.contains("replicaof"), "{conf}");
    assert_eq!(h.file("/etc/redis/redis.conf").matches("include /etc/redis/lucid.conf").count(), 1);
    let sentinel = h.file("/etc/redis/sentinel.conf");
    assert!(sentinel.contains("sentinel monitor lucid-us-east 10.0.0.5 6379 2\n") && sentinel.contains("sentinel auth-pass lucid-us-east 0123456789abcdef0123\n"), "{sentinel}");
    assert!(out.contains("\"sentinel_master\": \"lucid-us-east\""), "{out}");
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "redis", "--region", "us-east", "--external-ip", "10.0.0.6", "--replica-of", "10.0.0.5", "--password-file", &pw]);
    assert_eq!(rc, 0, "{out}");
    assert!(h.file("/etc/redis/lucid.conf").contains("replicaof 10.0.0.5 6379\n"));
    assert_eq!(h.file("/etc/redis/redis.conf").matches("include /etc/redis/lucid.conf").count(), 1, "included once");
    assert_eq!(h.file("/etc/redis/sentinel.conf"), sentinel, "Sentinel keeps its own file");
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "redis", "--external-ip", "10.0.0.5", "--password-file", &pw]);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --region <name>"), "{out}");
    std::fs::write(h.dir.join("short.pw"), "short\n").unwrap();
    let (rc, out, _) = h.run(&empty_header(), MEET_LINUX, &["--role", "redis", "--region", "us-east", "--external-ip", "10.0.0.5", "--password-file", &h.dir.join("short.pw").display().to_string()]);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --password-file <file> with the region's Redis password"), "{out}");
}

/// The node agent's text between `<<'AGENT_EOF'` and its end line.
fn agent_text(body: &str) -> &str {
    let start = body.find("<<'AGENT_EOF'\n").unwrap() + "<<'AGENT_EOF'\n".len();
    let len = body[start..].find("\nAGENT_EOF\n").unwrap();
    &body[start..start + len]
}

#[test]
fn the_node_agent_is_the_same_in_both_installers() {
    assert_eq!(agent_text(MEET_LINUX), agent_text(MEET_DOCKER));
    for l in ["docker kill --signal=SIGTERM", "systemctl kill --signal=SIGTERM", "/v1/nodes/health", "/v1/nodes/renew", "this node was removed"] {
        assert!(agent_text(MEET_LINUX).contains(l), "{l}");
    }
    for image in ["livekit/livekit-server:v1.13.11@sha256:", "caddy:2.10.2@sha256:", "coturn/coturn:4.7.0@sha256:", "redis:8.0.2@sha256:"] {
        let i = MEET_DOCKER.find(image).unwrap_or_else(|| panic!("{image}"));
        let digest: String = MEET_DOCKER[i + image.len()..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        assert_eq!(digest.len(), 64, "{image} pinned by digest");
    }
}

#[test]
fn docker_media_turn_and_redis_nodes_run_pinned_images_with_the_host_agent() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "media");
    let (tls_crt, tls_key, ca, pw) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string(), h.dir.join("redis.pw").display().to_string());
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &["--role", "media", "--region", "us-east", "--host", "media1.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("Done. Media node wss://media1.example.org:7443 in region us-east."), "{out}");
    let d = "/opt/lucid-relay-docker/node/media";
    let compose = h.file(&format!("{d}/compose.yaml"));
    assert!(compose.contains("image: livekit/livekit-server:v1.13.11@sha256:") && compose.contains("container_name: lucid-node-livekit") && compose.contains("network_mode: host") && compose.contains("init: true") && compose.contains("restart: on-failure"), "{compose}");
    assert!(compose.contains("image: caddy:2.10.2@sha256:"), "{compose}");
    let yaml = h.file(&format!("{d}/livekit.yaml"));
    assert!(yaml.contains("  address: 10.0.0.5:6379\n") && yaml.contains("  key1: secret1\n") && yaml.contains("  sort_by: rooms\n"), "{yaml}");
    let node: serde_json::Value = serde_json::from_str(&h.file("/etc/lucid-node/node.json")).unwrap();
    assert_eq!((node["service"].as_str(), node["control"].as_str()), (Some("lucid-node-livekit"), Some("docker")));
    assert!(log.contains("docker compose -p lucid-node-media -f") && log.contains(" up -d"), "{log}");
    assert!(log.contains("systemctl enable --now lucid-node-agent.timer"), "{log}");
    assert_eq!(h.file("/opt/lucid-node/lucid-node-agent"), format!("{}\n", agent_text(MEET_LINUX)));
    assert!(!log.contains(NODE_CODE));

    node_answer(&h, "turn");
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &["--role", "turn", "--region", "us-east", "--host", "turn1.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    assert_eq!(rc, 0, "{out}\n{log}");
    let turn = h.file("/opt/lucid-relay-docker/node/turn/turnserver.conf");
    assert!(turn.contains("static-auth-secret=0123456789abcdef\n") && turn.contains("realm=turn1.example.org\n") && turn.contains("denied-peer-ip=203.0.113.5\n") && turn.contains("denied-peer-ip=10.0.0.0-10.255.255.255\n"), "{turn}");
    assert!(h.file("/opt/lucid-relay-docker/node/turn/compose.yaml").contains("image: coturn/coturn:4.7.0@sha256:"));

    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &["--role", "redis", "--region", "us-east", "--external-ip", "10.0.0.6", "--replica-of", "10.0.0.5", "--password-file", &pw]);
    assert_eq!(rc, 0, "{out}\n{log}");
    let r = "/opt/lucid-relay-docker/node/redis";
    assert!(h.file(&format!("{r}/redis.conf")).contains("replicaof 10.0.0.5 6379\n"));
    assert!(h.file(&format!("{r}/sentinel/sentinel.conf")).contains("sentinel monitor lucid-us-east 10.0.0.5 6379 2\n"));
    let compose = h.file(&format!("{r}/compose.yaml"));
    assert!(compose.contains("image: redis:8.0.2@sha256:") && compose.contains("\"--sentinel\""), "{compose}");

    // refusals and uninstall
    let (rc, out, _) = h.run(&empty_header(), MEET_DOCKER, &["--role", "media", "--region", "us-east"]);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --join with the join code or the join file"), "{out}");
    let (rc, out, _) = h.run(&empty_header(), MEET_DOCKER, &["--role", "relay", "--region", "us-east"]);
    assert_eq!(rc, 1);
    assert!(out.starts_with("Usage: install (the default) or uninstall [--purge]."), "{out}");
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &["--role", "media", "uninstall"]);
    assert_eq!(rc, 0, "{out}");
    assert!(log.contains("docker compose -p lucid-node-media") && log.contains(" down"), "{log}");
    assert!(!h.has("/opt/lucid-node/lucid-node-agent"));
}

#[test]
fn docker_media_node_joins_by_azure_attestation() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "media");
    // the region's managed Redis takes TLS only (SC-1d P26)
    let mut answer: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("answer.json")).unwrap()).unwrap();
    answer["media"]["redis"] = serde_json::json!({"address": "lucid-us-east-redis-abc.eastus.redis.azure.net:10000", "password": "pw1", "tls": true});
    std::fs::write(h.dir.join("answer.json"), answer.to_string()).unwrap();
    std::fs::write(h.dir.join("nonce.json"), r#"{"ok": true, "nonce": "0123456789", "expires": 1764547500}"#).unwrap();
    std::fs::write(h.dir.join("attested.json"), r#"{"encoding": "pkcs7", "signature": "MIAGCSqGSIb3DQEHAqCAMIAC+/9="}"#).unwrap();
    let (tls_crt, tls_key, ca) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string());
    let base = ["--role", "media", "--region", "us-east", "--host", "media1.example.org", "--external-ip", "198.51.100.9/10.1.0.4", "--tls-cert", &tls_crt, "--tls-key", &tls_key];
    let mut args: Vec<&str> = base.to_vec();
    args.extend(["--attest", "azure", "--relay", RELAY_NODES, "--ca", &ca]);
    // the relay refuses for now only (Azure shows the instance updating; the cloud did not answer): asked again with a
    // new nonce each time
    std::fs::write(h.dir.join("join-busy"), "403 {\"error\": \"this instance is not running\"}\n503 {\"error\": \"the instance cannot be looked up in Azure (timeout); try again\"}\n").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &args);
    assert_eq!(rc, 0, "{out}\n{log}");
    let count = |log: &str, what: &str| log.lines().filter(|l| l.contains(what)).count();
    assert_eq!((count(&log, "/v1/nodes/nonce"), count(&log, "/metadata/attested/document"), count(&log, "/v1/nodes/join"), count(&log, "sleep 15")), (3, 3, 3, 2), "{log}");
    assert!(out.contains("The relay did not take this node yet (HTTP 403): this instance is not running. Trying again in 15 s (try 1 of 10)."), "{out}");
    assert!(out.contains("The relay did not take this node yet (HTTP 503): the instance cannot be looked up in Azure (timeout); try again. Trying again in 15 s (try 2 of 10)."), "{out}");
    assert!(out.contains("Node nd-0a1b2c3d4e5f joined region us-east as a media node"), "{out}");
    let cacert = format!("--cacert {}/etc/lucid-node/ca.crt", h.root.display());
    let nonce_call = log.lines().find(|l| l.contains("/v1/nodes/nonce")).unwrap();
    assert!(nonce_call.contains(&cacert) && nonce_call.contains("--proto =https"), "{nonce_call}");
    let imds = log.lines().find(|l| l.contains("169.254.169.254")).unwrap();
    assert!(imds.contains("-H Metadata: true") && imds.contains("/metadata/attested/document?api-version=2020-09-01&nonce=0123456789"), "{imds}");
    let order: Vec<usize> = ["/v1/nodes/nonce", "169.254.169.254", "/v1/nodes/join", "docker compose -p lucid-node-media"].iter().map(|u| log.find(u).unwrap()).collect();
    assert!(order[0] < order[1] && order[1] < order[2] && order[2] < order[3], "{log}");
    // the nonce is bound to the SubjectPublicKeyInfo of the key in the CSR
    let asked: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-nonce")).unwrap()).unwrap();
    let key = h.root.join("etc/lucid-node/node.key").display().to_string();
    let spki = Command::new(&h.bash).args(["-c", &format!("openssl pkey -in '{key}' -pubout -outform DER | sha256sum")]).output().unwrap();
    let spki = String::from_utf8_lossy(&spki.stdout).split_whitespace().next().unwrap().to_owned();
    assert_eq!(asked, serde_json::json!({"role": "media", "region": "us-east", "spki_sha256": spki}));
    let sent: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-join")).unwrap()).unwrap();
    assert_eq!(sent["attestation"], serde_json::json!({"provider": "azure", "nonce": "0123456789", "document": "MIAGCSqGSIb3DQEHAqCAMIAC+/9="}));
    assert_eq!((sent["role"].as_str(), sent["region"].as_str(), sent["address"].as_str()), (Some("media"), Some("us-east"), Some("wss://media1.example.org:7443")));
    assert!(sent["csr_pem"].as_str().unwrap().starts_with("-----BEGIN CERTIFICATE REQUEST-----") && sent.get("code").is_none(), "{sent}");
    // then exactly as after a code join
    let yaml = h.file("/opt/lucid-relay-docker/node/media/livekit.yaml");
    for l in ["  address: lucid-us-east-redis-abc.eastus.redis.azure.net:10000\n", "  use_tls: true\n", "  node_ip: 198.51.100.9\n"] {
        assert!(yaml.contains(l), "{l}: {yaml}");
    }
    let node: serde_json::Value = serde_json::from_str(&h.file("/etc/lucid-node/node.json")).unwrap();
    assert_eq!(node, serde_json::json!({"relay": RELAY_NODES, "role": "media", "region": "us-east", "node": "nd-0a1b2c3d4e5f", "service": "lucid-node-livekit", "control": "docker"}));
    assert!(log.contains("systemctl enable --now lucid-node-agent.timer"), "{log}");

    // the retries are bounded: 10 tries, then the refusal stands
    std::fs::write(h.dir.join("join-busy"), "403 {\"error\": \"this instance is not running\"}\n".repeat(10)).unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &args);
    assert_eq!(rc, 1);
    assert_eq!((count(&log, "/v1/nodes/nonce"), count(&log, "/v1/nodes/join"), count(&log, "sleep 15")), (10, 10, 9), "{log}");
    assert!(out.contains("The relay did not take this node (HTTP 403): this instance is not running. Nothing was started."), "{out}");
    assert!(!log.contains("docker compose -p") && !log.contains("systemctl enable"), "{log}");
    // any other refusal is final at once
    std::fs::write(h.dir.join("join-busy"), "403 {\"error\": \"this instance has already joined\"}\n").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &args);
    assert_eq!(rc, 1);
    assert_eq!((count(&log, "/v1/nodes/join"), count(&log, "sleep 15")), (1, 0), "{log}");
    assert!(out.contains("The relay did not take this node (HTTP 403): this instance has already joined. Nothing was started."), "{out}");

    // refusals: --join with --attest, an unknown provider, no relay, a refused nonce; redis and relay take no --attest
    let mut both: Vec<&str> = base.to_vec();
    both.extend(["--attest", "azure", "--join", NODE_CODE, "--relay", RELAY_NODES, "--ca", &ca]);
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &both);
    assert_eq!(rc, 1);
    assert!(out.contains("Pass --join or --attest, not both"), "{out}");
    assert!(!log.contains("/v1/nodes/") && !log.contains("docker compose -p"), "{log}");
    let mut other: Vec<&str> = base.to_vec();
    other.extend(["--attest", "oracle", "--relay", RELAY_NODES, "--ca", &ca]);
    let (rc, out, _) = h.run(&empty_header(), MEET_DOCKER, &other);
    assert_eq!(rc, 1);
    assert!(out.contains("Unknown --attest provider oracle: this installer attests Azure, AWS and Google Cloud instances (--attest azure, aws or gcp)."), "{out}");
    let mut alone: Vec<&str> = base.to_vec();
    alone.extend(["--attest", "azure"]);
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &alone);
    assert_eq!(rc, 1);
    assert!(out.contains("With --attest azure, also pass --relay"), "{out}");
    assert!(!log.contains("/v1/nodes/"), "{log}");
    std::fs::write(h.dir.join("nonce.json"), r#"{"error": "this scale set is not in the capacity policy"}"#).unwrap();
    std::fs::write(h.dir.join("nonce-status"), "403").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &args);
    assert_eq!(rc, 1);
    assert!(out.contains("The relay gave this node no join nonce (HTTP 403): this scale set is not in the capacity policy. Nothing was started."), "{out}");
    assert!(!log.contains("169.254.169.254") && !log.contains("/v1/nodes/join") && !log.contains("docker compose -p") && !log.contains("systemctl enable"), "{log}");
    for bad in [["--role", "redis", "--region", "us-east", "--attest", "azure"], ["--role", "relay", "--region", "us-east", "--attest", "azure"]] {
        let (rc, out, _) = h.run(&empty_header(), MEET_DOCKER, &bad);
        assert_eq!(rc, 1);
        assert!(out.starts_with("Usage: install (the default) or uninstall [--purge]."), "{out}");
    }
}

// ---- SC-1f: AWS and Google Cloud attestation ----

const AWS_DOCUMENT: &str = "{\n  \"accountId\" : \"123456789012\",\n  \"architecture\" : \"x86_64\",\n  \"availabilityZone\" : \"us-west-2a\",\n  \"instanceId\" : \"i-0123456789abcdef0\",\n  \"pendingTime\" : \"2026-12-01T12:00:00Z\",\n  \"region\" : \"us-west-2\",\n  \"version\" : \"2017-09-30\"\n}";
const AWS_RSA2048: &str = "MIAGCSqGSIb3DQEHAqCAMIACAQExDzANBglghkgBZQMEAgEFADCABgkqhkiG9w0BBwGggCSABIIB\nfnsKICAiYWNjb3VudElkIiA6ICIxMjM0NTY3ODkwMTIiCn0AAAAAAAA=\n";
const AWS_KEY_ID: &str = "ASIAEXAMPLENODEKEY01";
const AWS_SECRET: &str = "nodeSecret/Example+Key0123456789abcdefgh";
const AWS_TOKEN: &str = "IQoJb3JpZ2luX2VjEXAMPLE+session/token==";
const GCP_TOKEN: &str = "eyJhbGciOiJSUzI1NiIsImtpZCI6ImcxIn0.eyJhdWQiOiJ4In0.c2lnbmF0dXJl";

/// The relay's nonce and what an EC2 instance's IMDSv2 and a Compute Engine instance's metadata server answer.
fn cloud_metadata(h: &Host) {
    std::fs::write(h.dir.join("nonce.json"), r#"{"ok": true, "nonce": "0123456789", "expires": 1764547500}"#).unwrap();
    std::fs::write(h.dir.join("aws-document.json"), AWS_DOCUMENT).unwrap();
    std::fs::write(h.dir.join("aws-rsa2048"), AWS_RSA2048).unwrap();
    let creds = serde_json::json!({"Code": "Success", "Type": "AWS-HMAC", "AccessKeyId": AWS_KEY_ID, "SecretAccessKey": AWS_SECRET, "Token": AWS_TOKEN, "Expiration": "2026-12-01T18:00:00Z"});
    std::fs::write(h.dir.join("aws-credentials.json"), creds.to_string()).unwrap();
    std::fs::write(h.dir.join("gcp-identity.jwt"), format!("{GCP_TOKEN}\n")).unwrap();
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    use aws_lc_rs::hmac;
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), data.as_bytes()).as_ref().to_vec()
}

fn sha256_hex(s: &str) -> String {
    hex(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, s.as_bytes()).as_ref())
}

fn b64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The Signature Version 4 authorization STS checks for the node's GetCallerIdentity over `nonce` at `date` (the
/// relay's own signer, src/capacity_aws.rs, is checked against the AWS test suite).
fn sts_authorization(date: &str, nonce: &str) -> String {
    let day = &date[..8];
    let signed = "content-type;host;x-amz-date;x-amz-security-token;x-lucid-join-nonce";
    let canonical = format!(
        "POST\n/\n\ncontent-type:application/x-www-form-urlencoded; charset=utf-8\nhost:sts.us-west-2.amazonaws.com\nx-amz-date:{date}\nx-amz-security-token:{AWS_TOKEN}\nx-lucid-join-nonce:{nonce}\n\n{signed}\n{}",
        sha256_hex("Action=GetCallerIdentity&Version=2011-06-15")
    );
    let scope = format!("{day}/us-west-2/sts/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{date}\n{scope}\n{}", sha256_hex(&canonical));
    let mut k = hmac(format!("AWS4{AWS_SECRET}").as_bytes(), day);
    for part in ["us-west-2", "sts", "aws4_request"] {
        k = hmac(&k, part);
    }
    format!("AWS4-HMAC-SHA256 Credential={AWS_KEY_ID}/{scope}, SignedHeaders={signed}, Signature={}", hex(&hmac(&k, &to_sign)))
}

/// The AWS join either installer made: IMDSv2 with a session token, the nonce before the metadata, the document's
/// exact bytes and its PKCS #7, and the STS proof signed over the relay's nonce; the instance profile's secret never in
/// a command line.
fn check_aws_join(h: &Host, log: &str) {
    let token = log.lines().find(|l| l.contains("169.254.169.254/latest/api/token")).unwrap_or_else(|| panic!("{log}"));
    assert!(token.contains("-X PUT") && token.contains("-H X-aws-ec2-metadata-token-ttl-seconds: 300"), "{token}");
    for path in ["dynamic/instance-identity/document", "dynamic/instance-identity/rsa2048", "meta-data/iam/security-credentials/lucid-node"] {
        let l = log.lines().find(|l| l.ends_with(&format!("169.254.169.254/latest/{path}"))).unwrap_or_else(|| panic!("{path}: {log}"));
        assert!(l.contains("-H X-aws-ec2-metadata-token: imds-session-token"), "{l}");
    }
    let order: Vec<usize> = ["/v1/nodes/nonce", "latest/api/token", "/v1/nodes/join"].iter().map(|u| log.find(u).unwrap()).collect();
    assert!(order[0] < order[1] && order[1] < order[2], "{log}");
    assert!(!log.contains(AWS_SECRET), "the instance profile's secret never travels");
    let sent: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-join")).unwrap()).unwrap();
    let a = &sent["attestation"];
    assert_eq!((a["provider"].as_str(), a["nonce"].as_str()), (Some("aws"), Some("0123456789")), "{sent}");
    assert_eq!(a["document"].as_str(), Some(b64(AWS_DOCUMENT.as_bytes()).as_str()));
    assert_eq!(a["pkcs7"].as_str(), Some(AWS_RSA2048.replace('\n', "").as_str()));
    let date = a["sts"]["date"].as_str().unwrap();
    assert!(date.len() == 16 && date.as_bytes()[8] == b'T' && date.ends_with('Z'), "{date}");
    assert_eq!(a["sts"]["token"].as_str(), Some(AWS_TOKEN));
    assert_eq!(a["sts"]["authorization"].as_str(), Some(sts_authorization(date, "0123456789").as_str()));
    assert_eq!(a.as_object().unwrap().len(), 5);
    assert!(sent["csr_pem"].as_str().unwrap().starts_with("-----BEGIN CERTIFICATE REQUEST-----") && sent.get("code").is_none(), "{sent}");
}

/// The Google Cloud join either installer made: the identity token for the relay's nonce URL, format full.
fn check_gcp_join(h: &Host, log: &str) {
    let l = log.lines().find(|l| l.contains("metadata.google.internal")).unwrap_or_else(|| panic!("{log}"));
    assert!(l.contains(" -G ") && l.contains("-H Metadata-Flavor: Google") && l.contains("--data-urlencode format=full"), "{l}");
    assert!(l.contains(&format!("--data-urlencode audience={RELAY_NODES}/v1/nodes/join?nonce=0123456789")), "{l}");
    // the join request is the line ending in /v1/nodes/join (the identity line names it inside its audience)
    let order: Vec<usize> = ["/v1/nodes/nonce", "metadata.google.internal", "/v1/nodes/join\n"].iter().map(|u| log.find(u).unwrap()).collect();
    assert!(order[0] < order[1] && order[1] < order[2], "{log}");
    let sent: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-join")).unwrap()).unwrap();
    assert_eq!(sent["attestation"], serde_json::json!({"provider": "gcp", "nonce": "0123456789", "token": GCP_TOKEN}));
    assert_eq!((sent["role"].as_str(), sent["region"].as_str(), sent["address"].as_str()), (Some("turn"), Some("us-west"), Some("turn1.example.org")));
}

#[test]
fn meet_linux_turn_nodes_join_by_aws_and_gcp_attestation() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "turn");
    cloud_metadata(&h);
    let (tls_crt, tls_key, ca) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string());
    let base = ["--role", "turn", "--region", "us-west", "--host", "turn1.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--relay", RELAY_NODES, "--ca", &ca];
    let mut aws: Vec<&str> = base.to_vec();
    aws.extend(["--attest", "aws"]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &aws);
    assert_eq!(rc, 0, "{out}\n{log}");
    assert!(out.contains("Node nd-0a1b2c3d4e5f joined region us-west as a turn node"), "{out}");
    let asked: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(h.dir.join("sent-nonce")).unwrap()).unwrap();
    assert_eq!((asked["role"].as_str(), asked["region"].as_str()), (Some("turn"), Some("us-west")));
    check_aws_join(&h, &log);
    assert!(log.contains("systemctl enable coturn lucid-node-agent.timer"), "{log}");

    let mut gcp: Vec<&str> = base.to_vec();
    gcp.extend(["--attest", "gcp"]);
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &gcp);
    assert_eq!(rc, 0, "{out}\n{log}");
    check_gcp_join(&h, &log);
    assert!(!log.contains("169.254.169.254"), "{log}");

    // refusals: no instance profile credentials, an identity token that does not read; nothing joins either way
    std::fs::remove_file(h.dir.join("aws-credentials.json")).unwrap();
    std::fs::remove_file(h.dir.join("sent-join")).unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &aws);
    assert_eq!(rc, 1);
    assert!(out.contains("The instance profile's credentials do not read. Nothing was started."), "{out}");
    assert!(!log.contains("/v1/nodes/join") && !h.dir.join("sent-join").exists(), "{log}");
    std::fs::write(h.dir.join("gcp-identity.jwt"), "<html>not a token</html>\n").unwrap();
    let (rc, out, log) = h.run(&empty_header(), MEET_LINUX, &gcp);
    assert_eq!(rc, 1);
    assert!(out.contains("The instance identity token does not read. Nothing was started."), "{out}");
    // no join request (the identity line names /v1/nodes/join only inside its audience)
    assert!(!log.contains("/v1/nodes/join\n") && !log.ends_with("/v1/nodes/join"), "{log}");
}

#[test]
fn docker_turn_nodes_join_by_aws_and_gcp_attestation() {
    let Some(h) = node_host() else { return };
    node_answer(&h, "turn");
    cloud_metadata(&h);
    let (tls_crt, tls_key, ca) = (h.dir.join("tls.crt").display().to_string(), h.dir.join("tls.key").display().to_string(), h.dir.join("ca.crt").display().to_string());
    let base = ["--role", "turn", "--region", "us-west", "--host", "turn1.example.org", "--tls-cert", &tls_crt, "--tls-key", &tls_key, "--relay", RELAY_NODES, "--ca", &ca];
    for (attest, check) in [("aws", check_aws_join as fn(&Host, &str)), ("gcp", check_gcp_join)] {
        let mut args: Vec<&str> = base.to_vec();
        args.extend(["--attest", attest]);
        let (rc, out, log) = h.run(&empty_header(), MEET_DOCKER, &args);
        assert_eq!(rc, 0, "{attest}: {out}\n{log}");
        check(&h, &log);
        let order: Vec<usize> = ["/v1/nodes/join", "docker compose -p lucid-node-turn"].iter().map(|u| log.find(u).unwrap()).collect();
        assert!(order[0] < order[1], "{log}");
        assert!(h.file("/opt/lucid-relay-docker/node/turn/turnserver.conf").contains("static-auth-secret=0123456789abcdef\n"));
    }
}

/// The installers' cloud attestation text between `# aws_imds <path>` and `# node_join`.
fn attest_text(body: &str) -> &str {
    let start = body.find("\t# aws_imds <path>").unwrap();
    let len = body[start..].find("\t# node_join").unwrap();
    &body[start..start + len]
}

#[test]
fn the_cloud_attestation_is_the_same_in_both_installers() {
    assert_eq!(attest_text(MEET_LINUX), attest_text(MEET_DOCKER));
    let t = attest_text(MEET_LINUX);
    for l in [
        "http://169.254.169.254/metadata/attested/document?api-version=2020-09-01&nonce=$nonce",
        "http://169.254.169.254/latest/api/token",
        "dynamic/instance-identity/rsa2048",
        "x-lucid-join-nonce:%s",
        "provider: \"aws\"",
        "--data-urlencode \"audience=$relay_url/v1/nodes/join?nonce=$nonce\"",
        "provider: \"gcp\"",
    ] {
        assert!(t.contains(l), "{l}");
    }
}

#[test]
fn docker_install_marker_only_in_the_enroll_image() {
    let Some(h) = Host::new(true) else { return };
    let body = MEET_DOCKER.replace("@DEBIAN_DIGEST@", &format!("sha256:{}", "0".repeat(64)));
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}\n{log}");
    let image = format!("lucid-relay-local:{}", "a".repeat(64));
    assert!(log.contains(&format!("docker build -t {image} ")), "{log}");
    assert!(log.contains(&format!("docker build -t {image}-enroll ")), "{log}");
    assert!(log.contains(&format!("docker image rm -f {image}-enroll")), "{log}");
    let enroll = log.lines().find(|l| l.starts_with("docker run") && l.contains("meet enroll")).unwrap();
    assert!(enroll.contains(&format!("{image}-enroll lucid-relay meet enroll")) && enroll.contains("--deploy docker --profile standard --pki console") && enroll.contains("--code-file /run/code/code"), "{enroll}");
    let d = "/opt/lucid-relay-docker/meet";
    let compose = h.file(&format!("{d}/compose.yaml"));
    assert!(compose.contains("    init: true\n") && compose.contains("\"443:443\"") && compose.contains("network_mode: host"), "{compose}");
    assert!(compose.contains(&format!("image: {image}\n")) && !compose.contains("-enroll"));
    let runtime = h.dir.join("built");
    assert!(!std::fs::read_to_string(runtime.join("Dockerfile")).unwrap().contains("lucid-deploy"));
    assert!(std::fs::read_to_string(runtime.join("lucid-relay-run")).unwrap().contains("kill -TERM"));
    let turn = std::fs::read_to_string(h.dir.join("vol/turnserver.conf")).unwrap();
    assert!(turn.contains("denied-peer-ip=203.0.113.5\n") && !turn.contains("allowed-peer-ip=203.0.113.5"), "{turn}");
    assert!(out.contains("This installer did not write a firewall here"), "{out}");
    // --binary: no marker image.
    let bin = h.dir.join("fake-relay").display().to_string();
    std::fs::remove_file(h.root.join("opt/lucid-relay-docker/meet/deployed-by")).unwrap();
    let (rc, out, log) = h.run(&h.served(CONSOLE, "0.2.0"), &body, &["--binary", &bin, "--code-file", &h.code_file()]);
    assert_eq!(rc, 0, "{out}");
    assert!(!log.contains("-enroll"), "{log}");
    // Empty header: refused.
    let (rc, out, _) = h.run(&empty_header(), &body, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(out.contains("Docker is not offered under the High profile."), "{out}");
    // The placeholder digest refuses to run.
    let (rc, _, log) = h.run(&h.served(CONSOLE, "0.2.0"), MEET_DOCKER, &["--code-file", &h.code_file()]);
    assert_eq!(rc, 1);
    assert!(!log.contains("docker build"));
}
