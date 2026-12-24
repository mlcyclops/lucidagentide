# shellcheck shell=bash disable=SC2154,SC2034,SC1090,SC1091
# Lucid relay installer body: Meeting Hub on Debian or Ubuntu (contract AC-2b-D 5.2, 5.6 to 5.9).
# The console serves this body after a 10-line header that sets the LUCID_ variables; the program's
# `deploy script meet-linux` prints the same header with empty values. Every step is inside main and
# the last line runs it, so a cut download runs nothing. The script never reads the enrollment code:
# only the program does, from the terminal or from --code-file.
main() {
	set -euo pipefail
	umask 077

	# LUCID_DEPLOY_PREFIX roots every file the script touches (the stub tests run it in a folder).
	local P="${LUCID_DEPLOY_PREFIX:-}"
	local console="${LUCID_CONSOLE:-}" pins="${LUCID_PINS:-}" version="${LUCID_VERSION:-}"
	local arch="${LUCID_ARCH:-}" sha="${LUCID_SHA256:-}" hprofile="${LUCID_PROFILE:-}" enrollment="${LUCID_ENROLLMENT:-}"
	local served=0
	[ -n "$console" ] && served=1

	local U=lucid-meet OPT=/opt/lucid-meet ETC=/etc/lucid-meet STATE=/var/lib/lucid-meet UNIT=lucid-meet-relay
	local PROG=/opt/lucid-meet/lucid-relay MARKER=/opt/lucid-meet/.lucid-deploy LOCK=/run/lucid-relay-deploy.lock
	local RUN_ENV=/run/lucid-relay-deploy.env FW_FILE=/etc/lucid-relay-firewall.nft
	local RELAY_PORTS="443 3478 5349"
	local PORT_WORDS="TCP 443, UDP and TCP 3478, TCP 5349, UDP 49160 to 49260"
	local W_USAGE="Usage: install (the default) or uninstall [--purge]. Options: --profile high or standard, --admins <emails>, --host <name>, --turn-host <name>, --clients <CIDRs>, --pki-dir <folder>, --ca <file>, --root <file>, --code-file <path>, --external-ip <public>[/<private>], --allow-peer <CIDR>, --ssh-from <CIDR>, --no-firewall, --firewall-force, --binary <path>, --console <url>, --pins <pins>. Node roles (SC-1): --role relay, media, turn or redis, --region <name>, --join <code or file> or --attest azure, aws or gcp, --relay <url>, --tls-cert <file>, --tls-key <file>, --sfu-port <port>, --replica-of <address>, --password-file <file>."

	# Globals, so the exit trap still sees them after main returns.
	LUCID_RM_MARKER="" LUCID_TMP=""
	LUCID_ROLLBACK=()
	# The unit file of a program installed before signed releases, while this run has replaced it but no full
	# rollback is armed yet (step 10 to step 12), and whether this run created it. A failure in that window
	# (the firewall step) puts the unit back without stopping the relay that still runs the adopted program.
	LUCID_UNIT_RESTORE="" LUCID_UNIT_WAS_NEW=""
	cleanup() {
		if [ -n "${LUCID_RM_MARKER:-}" ]; then rm -f "$LUCID_RM_MARKER"; fi
		if [ -n "${LUCID_TMP:-}" ]; then rm -rf "$LUCID_TMP"; fi
		if [ "${#LUCID_ROLLBACK[@]}" != 0 ]; then
			systemctl stop lucid-meet-relay || true
			"${LUCID_ROLLBACK[@]}"
			printf '%s\n' 'Relay stopped. Check the approved inventory and restore point before starting any reader.' >&2
		elif [ -n "${LUCID_UNIT_RESTORE:-}" ]; then
			restore_unit "$LUCID_UNIT_RESTORE"
			printf '%s\n' 'The relay unit file was put back as it was before this run.' >&2
		fi
	}
	trap cleanup EXIT
	# The unit file as it was before this run: the saved `.legacy` copy, or none when this run created it.
	restore_unit() {
		local unit=$1
		if [ -f "$unit.legacy" ]; then
			mv -f "$unit.legacy" "$unit"
		elif [ "${LUCID_UNIT_WAS_NEW:-}" = 1 ]; then
			rm -f "$unit"
		fi
		systemctl daemon-reload || true
	}
	# The rollback of a first signed install over a program installed before signed releases: the adopted
	# program and the unit file it ran under. Called from the exit trap with every value as an argument.
	restore_legacy() {
		local unit=$1
		shift
		"$@"
		restore_unit "$unit"
	}

	say() { printf '%s\n' "$*"; }
	die() { printf '%s\n' "$1" >&2; exit "${2:-1}"; }
	need() { [ "$1" -ge 2 ] || die "$W_USAGE"; }
	local SAFE_RE='^[][A-Za-z0-9._:,/@+=;-]*$'
	safe() { [[ $1 =~ $SAFE_RE ]]; }
	cidr_ok() { [[ $1 =~ ^[0-9A-Fa-f.:]+/[0-9]{1,3}$ ]]; }
	# put <file> <mode> <owner:group>: stdin into a new file, renamed into place.
	put() {
		local f="$P$1" t
		t="$(dirname "$f")/.$(basename "$f").new"
		rm -f "$t"
		cat >"$t"
		chmod "$2" "$t"
		chown "$3" "$t"
		mv -f "$t" "$f"
	}
	have() { command -v "$1" >/dev/null 2>&1; }
	tty_ok() { (: </dev/tty) 2>/dev/null; }

	# ---- arguments (5.1) ----
	local action=install purge=0 profile="" admins="" host="" turn_host="" pki_dir="" ca_file="" code_file=""
	local external="" ssh_from="" no_fw=0 fw_force=0 binary="" opt_console="" opt_pins=""
	local role=relay region="" join="" attest="" relay_url="" tls_cert="" tls_key="" sfu_port=7443 replica_of="" password_file=""
	local -a allow_peers=()
	while [ $# -gt 0 ]; do
		case "$1" in
		install | uninstall) action=$1; shift ;;
		--role) need $#; role=$2; shift 2 ;;
		--region) need $#; region=$2; shift 2 ;;
		--join) need $#; join=$2; shift 2 ;;
		--attest) need $#; attest=$2; shift 2 ;;
		--relay) need $#; relay_url=$2; shift 2 ;;
		--tls-cert) need $#; tls_cert=$2; shift 2 ;;
		--tls-key) need $#; tls_key=$2; shift 2 ;;
		--sfu-port) need $#; sfu_port=$2; shift 2 ;;
		--replica-of) need $#; replica_of=$2; shift 2 ;;
		--password-file) need $#; password_file=$2; shift 2 ;;
		--purge) purge=1; shift ;;
		--profile) need $#; profile=$2; shift 2 ;;
		--admins) need $#; admins=$2; shift 2 ;;
		--host) need $#; host=$2; shift 2 ;;
		--turn-host) need $#; turn_host=$2; shift 2 ;;
		--pki-dir) need $#; pki_dir=$2; shift 2 ;;
		--ca) need $#; ca_file=$2; shift 2 ;;
		--code-file) need $#; code_file=$2; shift 2 ;;
		--external-ip) need $#; external=$2; shift 2 ;;
		--allow-peer) need $#; cidr_ok "$2" || die "$W_USAGE"; allow_peers+=("$2"); shift 2 ;;
		--ssh-from) need $#; cidr_ok "$2" || die "$W_USAGE"; ssh_from=$2; shift 2 ;;
		--no-firewall) no_fw=1; shift ;;
		--firewall-force) fw_force=1; shift ;;
		--binary) need $#; binary=$2; shift 2 ;;
		--console) need $#; opt_console=$2; shift 2 ;;
		--pins) need $#; opt_pins=$2; shift 2 ;;
		*) die "$W_USAGE" ;;
		esac
	done
	case "$profile" in "" | high | standard) ;; *) die "$W_USAGE" ;; esac
	if [ "$purge" = 1 ] && [ "$action" != uninstall ]; then die "$W_USAGE"; fi
	local v
	for v in "$admins" "$host" "$turn_host" "$opt_console" "$opt_pins" "$relay_url" "$replica_of" "$sfu_port" "$attest"; do safe "$v" || die "$W_USAGE"; done
	case "$role" in relay | media | turn | redis) ;; *) die "$W_USAGE" ;; esac
	if [ "$role" = relay ] && [ -n "$join$attest$relay_url$tls_cert$tls_key$replica_of$password_file" ]; then die "$W_USAGE"; fi
	if [ "$role" = redis ] && [ -n "$attest" ]; then die "$W_USAGE"; fi
	if [ -n "$region" ] && ! [[ $region =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]]; then die "$W_USAGE"; fi
	[[ $sfu_port =~ ^[0-9]{1,5}$ ]] && [ "$sfu_port" -ge 1 ] && [ "$sfu_port" -le 65535 ] || die "$W_USAGE"
	if [ -n "$external" ] && ! [[ $external =~ ^[0-9A-Fa-f.:]+(/[0-9A-Fa-f.:]+)?$ ]]; then die "$W_USAGE"; fi

	[ "$(id -u)" = 0 ] || die "Run this as root (sudo)."

	# ---- one run at a time (R3-L5) ----
	exec 9>"$P$LOCK"
	flock -n 9 || die "Another run of this installer is in progress. Wait for it to finish."

	# ---- helpers for listeners and the firewall (5.6) ----
	# listeners: "<proto> <port> <address> <process>" per listening socket.
	listeners() {
		{ ss -Hltnup 2>/dev/null || true; } | awk '{
			proto = $1; loc = $5; proc = "-"
			if (match($0, /users:\(\("[^"]+"/)) proc = substr($0, RSTART + 9, RLENGTH - 10)
			n = split(loc, a, ":"); port = a[n]; addr = substr(loc, 1, length(loc) - length(port) - 1)
			print proto, port, addr, proc
		}'
	}
	ssh_ports() {
		{
			listeners | awk '$1 == "tcp" && $4 == "sshd" { print $2 }'
			if systemctl is-active --quiet ssh.socket 2>/dev/null; then
				{ systemctl show -p Listen --value ssh.socket 2>/dev/null || true; } | tr ' ' '\n' | sed -n 's/.*:\([0-9][0-9]*\)$/\1/p'
			fi
		} | sort -un | paste -sd, -
	}
	other_listeners() {
		local sp
		sp=" $(ssh_ports | tr ',' ' ') "
		listeners | awk -v rp=" $RELAY_PORTS " -v sp="$sp" '{
			if ($3 ~ /^(127\.|\[::1\]|::1$|\[::ffff:127\.)/) next
			if (index(rp, " " $2 " ")) next
			if ($4 == "lucid-relay" || $4 == "turnserver" || $4 == "sshd") next
			if ($4 == "systemd" && index(sp, " " $2 " ")) next
			if ($1 == "udp" && ($2 == "68" || $2 == "546")) next
			# systemd-resolved LLMNR and mDNS, on by default on Debian and Ubuntu cloud images: closing them is harmless.
			if ($4 == "systemd-resolve" && ($2 == "5355" || $2 == "5353")) next
			print $4 " (" $1 " " $2 ")"
		}' | sort -u | paste -sd, - | sed 's/,/, /g'
	}
	fw_kind() {
		local out t
		if have ufw; then
			out=$(ufw status 2>/dev/null || true)
			if grep -q '^Status: active' <<<"$out"; then say ufw; return; fi
		fi
		if systemctl is-active --quiet firewalld 2>/dev/null; then say firewalld; return; fi
		if have nft; then
			out=$(nft list ruleset 2>/dev/null || true)
			if awk '$1 == "table" { t = $2 " " $3 } /hook input/ && /policy drop/ && t != "inet lucid_relay" { f = 1 } END { exit !f }' <<<"$out"; then
				say nftables; return
			fi
		fi
		for t in iptables-save ip6tables-save iptables-legacy-save ip6tables-legacy-save; do
			if have "$t"; then
				out=$("$t" 2>/dev/null || true)
				if grep -Eq '^(:INPUT DROP|-A INPUT )' <<<"$out"; then say "${t%-save}"; return; fi
			fi
		done
	}
	fw_state() { printf '%s;%s;%s' "$(fw_kind)" "$(other_listeners)" "$(ssh_ports)"; }

	# ---- helpers for the coturn file (5.2 step 9) ----
	# host_addrs: every non-loopback address `ip -o addr show` lists, then the --external-ip public and
	# private parts, in that order, each once.
	host_addrs() {
		{
			{ ip -o addr show 2>/dev/null || true; } | awk '$2 != "lo" { split($4, a, "/"); if (a[1] !~ /^127\./ && a[1] != "::1") print a[1] }'
			if [ -n "$external" ]; then
				say "${external%%/*}"
				if [[ $external == */* ]]; then say "${external#*/}"; fi
			fi
		} | awk 'NF && !seen[$0]++'
	}
	# v6_range <CIDR>: "<first>-<last>", each written as Python's ipaddress writes it (RFC 5952).
	v6_range() {
		local ip=${1%/*} len=${1#*/} head tail i n bits m lo hi
		local -a h=() t=() full=() los=() his=()
		if [[ $ip == *::* ]]; then head=${ip%%::*}; tail=${ip#*::}; else head=$ip; tail=""; fi
		if [ -n "$head" ]; then IFS=: read -ra h <<<"$head"; fi
		if [ -n "$tail" ]; then IFS=: read -ra t <<<"$tail"; fi
		full=("${h[@]}")
		for ((i = ${#h[@]} + ${#t[@]}; i < 8; i++)); do full+=(0); done
		full+=("${t[@]}")
		for ((i = 0; i < 8; i++)); do
			n=$((16#${full[i]:-0}))
			bits=$((len - 16 * i))
			if [ "$bits" -le 0 ]; then m=0; elif [ "$bits" -ge 16 ]; then m=65535; else m=$(((65535 << (16 - bits)) & 65535)); fi
			lo=$((n & m)); hi=$((lo | (~m & 65535)))
			los+=("$(printf '%x' "$lo")"); his+=("$(printf '%x' "$hi")")
		done
		printf '%s-%s\n' "$(v6_text "${los[@]}")" "$(v6_text "${his[@]}")"
	}
	# v6_text <8 hextets>: the longest run of two or more zero hextets (the first on a tie) becomes "::".
	v6_text() {
		local -a x=("$@")
		local i best=-1 bestlen=0 run=0 start=0 out=""
		for ((i = 0; i < 8; i++)); do
			if [ "${x[i]}" = 0 ]; then
				if [ "$run" = 0 ]; then start=$i; fi
				run=$((run + 1))
				if [ "$run" -gt "$bestlen" ]; then best=$start; bestlen=$run; fi
			else
				run=0
			fi
		done
		if [ "$bestlen" -lt 2 ]; then
			out=$(IFS=:; printf '%s' "${x[*]}")
		else
			local left="" right=""
			if [ "$best" -gt 0 ]; then left=$(IFS=:; printf '%s' "${x[*]:0:best}"); fi
			if [ $((best + bestlen)) -lt 8 ]; then right=$(IFS=:; printf '%s' "${x[*]:best+bestlen}"); fi
			out="$left::$right"
		fi
		printf '%s' "$out"
	}
	peer_range() {
		local c=$1 ip len a b cc d n mask lo hi
		if [[ $c == *:* ]]; then v6_range "$c"; return; fi
		ip=${c%/*}; len=${c#*/}
		IFS=. read -r a b cc d <<<"$ip"
		n=$(((a << 24) | (b << 16) | (cc << 8) | d))
		if [ "$len" -eq 0 ]; then mask=0; else mask=$(((0xFFFFFFFF << (32 - len)) & 0xFFFFFFFF)); fi
		lo=$((n & mask)); hi=$((lo | (~mask & 0xFFFFFFFF)))
		printf '%d.%d.%d.%d-%d.%d.%d.%d\n' $((lo >> 24 & 255)) $((lo >> 16 & 255)) $((lo >> 8 & 255)) $((lo & 255)) \
			$((hi >> 24 & 255)) $((hi >> 16 & 255)) $((hi >> 8 & 255)) $((hi & 255))
	}
	# turn_conf <secret> <realm> <cert> <key> <allowed|denied>: the coturn file.
	turn_conf() {
		local r a p
		cat <<EOF
# coturn for Lucid Meet. Written by the Lucid relay installer; run the installer again to change it.
# Credentials are coturn REST credentials minted by the relay for certificate-authenticated
# participants only: no static users, so this is not an open relay.
listening-port=3478
tls-listening-port=5349
min-port=49160
max-port=49260
fingerprint
use-auth-secret
static-auth-secret=$1
realm=$2
cert=$3
pkey=$4
no-tlsv1
no-tlsv1_1
no-cli
no-multicast-peers
no-tcp-relay
no-rfc5780
no-stun-backward-compatibility
response-origin-only-with-rfc5780
total-quota=100
stale-nonce=600
EOF
		for r in 0.0.0.0-0.255.255.255 10.0.0.0-10.255.255.255 100.64.0.0-100.127.255.255 127.0.0.0-127.255.255.255 \
			169.254.0.0-169.254.255.255 172.16.0.0-172.31.255.255 192.0.0.0-192.0.0.255 192.168.0.0-192.168.255.255 \
			198.18.0.0-198.19.255.255 224.0.0.0-255.255.255.255 ::1 ::ffff:0.0.0.0-::ffff:255.255.255.255 \
			64:ff9b::-64:ff9b::ffff:ffff fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff; do
			say "denied-peer-ip=$r"
		done
		for p in "${allow_peers[@]}"; do say "allowed-peer-ip=$(peer_range "$p")"; done
		while IFS= read -r a; do
			say "$5-peer-ip=$a"
		done < <(host_addrs)
		if [ -n "$external" ]; then say "external-ip=$external"; fi
		cat <<'EOF'
# Logs: one copy, to syslog, which journald keeps (journalctl -u coturn). At the default level coturn
# writes one summary per TURN session when it closes. No verbose: that logs every request.
log-file=syslog
no-stdout-log
simple-log
EOF
	}

	# ---- helpers for the deploy env file (6.3 step 10) ----
	local d_host="" d_turn="" d_clients="" d_pki=""
	read_env() {
		local f="$P$1" k val
		[ -f "$f" ] || return 1
		while IFS='=' read -r k val; do
			safe "$val" || die "The relay program does not run on this host: $1 does not read"
			case "$k" in
			HOST) d_host=$val ;;
			TURN_HOST) d_turn=$val ;;
			CLIENTS) d_clients=$val ;;
			PKI) d_pki=$val ;;
			"") ;;
			*) die "The relay program does not run on this host: $1 does not read" ;;
			esac
		done <"$f"
	}
	installed_version() { { "$P$PROG" --version 2>/dev/null || true; } | awk 'NR == 1 { print $NF }'; }
	enrolled_url() { { grep -o '"fleetUrl"[[:space:]]*:[[:space:]]*"[^"]*"' "$P$STATE/fleet.json" 2>/dev/null || true; } | awk -F'"' 'NR == 1 { print $4 }'; }

	# ================= node roles (contract SC-1 2.2, 2.3, 2.5; P26) =================
	# media: LiveKit (pinned) joined to its region's LiveKit cluster through the region's Redis, behind Caddy for TLS;
	# turn: coturn with the relay's REST secret; both join with a one-time code from the Admin Console (Add capacity),
	# or on a cloud instance of the region's group with the cloud's attestation of the instance (--attest azure, SC-1d;
	# --attest aws or gcp, SC-1f), and run the node agent, which reports health with the node certificate and drains
	# LiveKit when the relay says.
	# redis: Redis with Sentinel for a region's on-premises LiveKit cluster (three hosts: one, then two with
	# --replica-of). None of them writes a firewall: the words say which ports to open.
	local NODE_ETC=/etc/lucid-node NODE_OPT=/opt/lucid-node AGENT=lucid-node-agent node_service="" node_control=systemd
	local LIVEKIT_VERSION=1.13.11
	local LIVEKIT_SHA256_AMD64=1e9ee90ca301e1842b2887fc77cb122759756a9c8aeb4334ee91de3325ec43fb
	local LIVEKIT_SHA256_ARM64=2af6ce091d6b3c79d1677f8ff1bbb91a8007f40b2325c059b52d38383c0830b6
	local W_NODE_JOIN="Pass --join with the join code or the join file from the Admin Console (Add capacity), or --attest azure, aws or gcp on an instance of the region's scale set, Auto Scaling group or managed instance group, --role media or turn and --region."
	local W_NODE_CODE="With a join code, also pass --relay <https address of the relay's nodes port> and --ca <the organization CA file>."
	local W_NODE_ATTEST="With --attest $attest, also pass --relay <https address of the relay's nodes port>, --ca <the organization CA file> and --region."
	local W_NODE_BOTH="Pass --join or --attest, not both: --join takes a code from the Admin Console, --attest joins a cloud instance of the region's group without one."
	local W_NODE_FILE="The join file is not one from the Admin Console, or it is for another role or region."
	local W_NODE_TLS="Pass --host <this node's DNS name> and --tls-cert and --tls-key: a publicly trusted certificate and key for it."
	local W_NODE_REGION="Pass --region <name> (lower-case letters, digits and hyphens)."
	local W_REDIS_PW="Pass --password-file <file> with the region's Redis password (the same file on every Redis host of the region)."
	node_os() {
		local id ver
		id=$(. "$P/etc/os-release" 2>/dev/null && printf '%s' "${ID:-}") || true
		ver=$(. "$P/etc/os-release" 2>/dev/null && printf '%s' "${VERSION_ID:-}") || true
		case "$id $ver" in
		"debian 12" | "debian 13" | "ubuntu 22.04" | "ubuntu 24.04") ;;
		*) die "This installer supports Debian 12 or 13 and Ubuntu 22.04 or 24.04. This host is ${id:-unknown} ${ver:-}." ;;
		esac
		[ -d "$P/run/systemd/system" ] || die "This installer needs systemd."
	}
	node_apt() {
		DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get -o Dpkg::Options::=--force-confold update
		DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get -o Dpkg::Options::=--force-confold install -y --no-install-recommends "$@"
	}
	# yaml_ok <value>: a value written into a YAML or config file as is (no quote, colon-space, hash or newline).
	yaml_ok() { [[ $1 =~ ^[A-Za-z0-9._:/@+=-]+$ ]]; }
	# The node agent: every 15 s it reports this node's readings to the relay with the node certificate (SC-1 3.1) and
	# acts on the answer: `drain` sends LiveKit its first stop signal (its own node selector then gives it no new room),
	# `stop` the second (LiveKit closes its rooms; the relay moves those calls), `renew` gets a new certificate, and a
	# removed node stops its service.
	node_agent() {
		put "$NODE_OPT/$AGENT" 0755 root:root <<'AGENT_EOF'
#!/bin/bash
# Lucid node agent (contract SC-1 2.2, 3.1). Written by the Lucid relay installer; run it again to change it.
set -euo pipefail
etc=/etc/lucid-node
run=/run/lucid-node
mkdir -p "$run"
relay=$(jq -r .relay "$etc/node.json")
role=$(jq -r .role "$etc/node.json")
service=$(jq -r .service "$etc/node.json")
control=$(jq -r '.control // "systemd"' "$etc/node.json")
# The service: a systemd unit, or (meet-docker.sh) a container whose init passes signals on.
running() {
	if [ "$control" = docker ]; then [ "$(docker inspect -f '{{.State.Running}}' "$service" 2>/dev/null)" = true ]; else systemctl is-active --quiet "$service"; fi
}
stop_signal() {
	if [ "$control" = docker ]; then docker kill --signal=SIGTERM "$service" >/dev/null || true; else systemctl kill --signal=SIGTERM "$service" || true; fi
}
stop_all() {
	if [ "$control" = docker ]; then docker stop "$service" >/dev/null || true; else systemctl disable --now "$service" || true; fi
	systemctl disable --now lucid-node-agent.timer || true
}
tls=(--cert "$etc/node.crt" --key "$etc/node.key" --cacert "$etc/ca.crt")
now=$(date +%s)
# cpu_pct: the host's busy share since the last report
read -r _ u n s i w q sq st _ </proc/stat
total=$((u + n + s + i + w + q + sq + st))
idle=$((i + w))
cpu=0
if [ -f "$run/cpu" ]; then
	read -r t0 i0 at0 <"$run/cpu"
	if [ "$total" -gt "$t0" ]; then cpu=$(((100 * ((total - t0) - (idle - i0))) / (total - t0))); fi
fi
# egress: bytes sent by every interface but lo since the last report
tx=$(awk -F'[: ]+' 'NR > 2 && $2 != "lo" { s += $11 } END { printf "%.0f", s + 0 }' /proc/net/dev)
mbps=0
if [ -f "$run/tx" ]; then
	read -r tx0 at0 <"$run/tx"
	if [ "$now" -gt "$at0" ] && [ "$tx" -ge "$tx0" ]; then mbps=$(((tx - tx0) * 8 / (now - at0) / 1000000)); fi
fi
printf '%s %s %s\n' "$total" "$idle" "$now" >"$run/cpu"
printf '%s %s\n' "$tx" "$now" >"$run/tx"
if [ "$role" = media ]; then
	m=$(curl -fsS --max-time 5 http://127.0.0.1:6789/metrics 2>/dev/null || true)
	rooms=$(awk '$1 ~ /^livekit_room_total([{]|$)/ { s += $2 } END { printf "%.0f", s + 0 }' <<<"$m")
	people=$(awk '$1 ~ /^livekit_participant_total([{]|$)/ { s += $2 } END { printf "%.0f", s + 0 }' <<<"$m")
	if running; then
		lk=serving
		if [ -f "$run/drain-sent" ]; then lk=draining; fi
	else
		lk=stopped
	fi
	body=$(jq -cn --argjson r "$rooms" --argjson p "$people" --argjson e "$mbps" --argjson c "$cpu" --arg l "$lk" '{rooms: $r, participants: $p, egress_mbps: $e, cpu_pct: $c, livekit: $l}')
else
	allocations=$(ss -Hun state all 2>/dev/null | awk '{ n = split($4, a, ":"); p = a[n] + 0; if (p >= 49160 && p <= 49260) c++ } END { print c + 0 }')
	body=$(jq -cn --argjson a "$allocations" --argjson e "$mbps" --argjson c "$cpu" '{allocations: $a, relay_mbps: $e, cpu_pct: $c}')
fi
answer=$(curl -sS --max-time 10 "${tls[@]}" -H 'Content-Type: application/json' --data-binary "$body" "$relay/v1/nodes/health" || true)
if [ "$(jq -r '.error // empty' <<<"$answer" 2>/dev/null)" = "this node was removed" ]; then
	stop_all
	exit 0
fi
if [ "$role" = media ] && [ "$(jq -r '.drain // false' <<<"$answer" 2>/dev/null)" = true ] && [ ! -f "$run/drain-sent" ]; then
	stop_signal
	touch "$run/drain-sent"
fi
if [ "$role" = media ] && [ "$(jq -r '.stop // false' <<<"$answer" 2>/dev/null)" = true ] && [ ! -f "$run/stop-sent" ]; then
	stop_signal
	touch "$run/stop-sent"
fi
if [ "$(jq -r '.renew // false' <<<"$answer" 2>/dev/null)" = true ]; then
	umask 077
	openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=lucid-node" -keyout "$etc/node.key.new" -out "$run/node.csr" 2>/dev/null
	renewed=$(jq -cn --rawfile c "$run/node.csr" '{csr_pem: $c}' | curl -sS --max-time 30 "${tls[@]}" -H 'Content-Type: application/json' --data-binary @- "$relay/v1/nodes/renew" || true)
	if [ "$(jq -r '.ok // false' <<<"$renewed" 2>/dev/null)" = true ]; then
		jq -r '.cert_pem + .chain_pem' <<<"$renewed" >"$etc/node.crt.new"
		mv -f "$etc/node.key.new" "$etc/node.key"
		mv -f "$etc/node.crt.new" "$etc/node.crt"
	else
		rm -f "$etc/node.key.new"
	fi
fi
AGENT_EOF
		put "/etc/systemd/system/$AGENT.service" 0644 root:root <<EOF
[Unit]
Description=Lucid node agent (health reports to the relay)
After=network-online.target

[Service]
Type=oneshot
ExecStart=$NODE_OPT/$AGENT
EOF
		put "/etc/systemd/system/$AGENT.timer" 0644 root:root <<EOF
[Unit]
Description=Lucid node agent every 15 seconds

[Timer]
OnBootSec=10s
OnUnitActiveSec=15s
AccuracySec=1s

[Install]
WantedBy=timers.target
EOF
	}
	# aws_imds <path> <file> <IMDSv2 session token>: one EC2 Instance Metadata Service read into $LUCID_TMP/<file>; the
	# HTTP status on stdout.
	aws_imds() {
		local s
		s=$(curl -sS --max-time 10 --noproxy '*' -H "X-aws-ec2-metadata-token: $3" -o "$LUCID_TMP/$2" -w '%{http_code}' "http://169.254.169.254/latest/$1") || s=000
		printf '%s' "$s"
	}
	# hmac256 <openssl macopt> <data>: HMAC-SHA256 in hex (AWS Signature Version 4's key chain).
	hmac256() { printf '%s' "$2" | openssl dgst -sha256 -mac HMAC -macopt "$1" | awk '{ print $NF }'; }
	# node_attest <address>: the automatic join (SC-1d, SC-1f) in $LUCID_TMP/join.json. The relay's nodes port gives a
	# single-use nonce bound to the node key's SubjectPublicKeyInfo, and the cloud vouches for this instance and that
	# nonce; the relay checks it and that the instance belongs to the region's group for the role.
	#   azure: the Instance Metadata Service signs a document carrying the nonce and this instance's vmId.
	#   aws: IMDSv2 gives the instance identity document and its RSA-2048 PKCS #7 signature, and the instance profile's
	#        credentials sign an STS GetCallerIdentity request carrying the nonce in its header x-lucid-join-nonce
	#        (Signature Version 4), which the relay sends to STS itself; the credentials never leave this host.
	#   gcp: the metadata server issues an identity token whose audience is the relay's nonce URL (format=full).
	node_attest() {
		local spki nonce doc status why
		spki=$(openssl pkey -in "$P$NODE_ETC/node.key" -pubout -outform DER 2>/dev/null | sha256sum | awk '{ print $1 }') || spki=""
		[[ $spki =~ ^[0-9a-f]{64}$ ]] || die "The node key does not read. Nothing was started."
		jq -n --arg role "$role" --arg region "$region" --arg spki "$spki" '{role: $role, region: $region, spki_sha256: $spki}' >"$LUCID_TMP/nonce-ask.json"
		status=$(curl -sS --max-time 30 --proto =https --cacert "$P$NODE_ETC/ca.crt" -H 'Content-Type: application/json' \
			--data-binary @"$LUCID_TMP/nonce-ask.json" -o "$LUCID_TMP/nonce.json" -w '%{http_code}' "$relay_url/v1/nodes/nonce") || status=000
		if [ "$status" != 200 ]; then
			why=$(jq -r '.error // empty' "$LUCID_TMP/nonce.json" 2>/dev/null) || why=""
			die "The relay gave this node no join nonce (HTTP $status): ${why:-no answer}. Nothing was started."
		fi
		nonce=$(jq -r '.nonce // empty' "$LUCID_TMP/nonce.json" 2>/dev/null) || nonce=""
		[[ $nonce =~ ^[0-9]{10}$ ]] || die "The relay's answer does not read. Nothing was started."
		case "$attest" in
		azure)
			status=$(curl -sS --max-time 30 --noproxy '*' -H 'Metadata: true' -o "$LUCID_TMP/attested.json" -w '%{http_code}' \
				"http://169.254.169.254/metadata/attested/document?api-version=2020-09-01&nonce=$nonce") || status=000
			[ "$status" = 200 ] || die "The Azure Instance Metadata Service gave no attested document (HTTP $status): --attest azure works only on an Azure virtual machine. Nothing was started."
			doc=$(jq -r '.signature // empty' "$LUCID_TMP/attested.json" 2>/dev/null | tr -d ' \r\n') || doc=""
			[[ $doc =~ ^[A-Za-z0-9+/]+=*$ ]] || die "The Azure attested document does not read. Nothing was started."
			jq -n --arg nonce "$nonce" --arg doc "$doc" --arg role "$role" --arg region "$region" --arg address "$1" --rawfile csr "$LUCID_TMP/node.csr" \
				'{attestation: {provider: "azure", nonce: $nonce, document: $doc}, role: $role, region: $region, address: $address, csr_pem: $csr}' >"$LUCID_TMP/join.json"
			;;
		aws)
			local imds_token role_name key_id secret token aws_region amz_date day host canonical scope to_sign k sig pkcs7
			local body='Action=GetCallerIdentity&Version=2011-06-15' form='application/x-www-form-urlencoded; charset=utf-8'
			status=$(curl -sS --max-time 10 --noproxy '*' -X PUT -H 'X-aws-ec2-metadata-token-ttl-seconds: 300' -o "$LUCID_TMP/imds-token" -w '%{http_code}' \
				"http://169.254.169.254/latest/api/token") || status=000
			[ "$status" = 200 ] || die "The EC2 Instance Metadata Service gave no session token (HTTP $status): --attest aws works only on an EC2 instance with IMDSv2. Nothing was started."
			imds_token=$(tr -d ' \r\n' <"$LUCID_TMP/imds-token")
			if [ "$(aws_imds dynamic/instance-identity/document document.json "$imds_token")" != 200 ] || [ "$(aws_imds dynamic/instance-identity/rsa2048 rsa2048 "$imds_token")" != 200 ]; then
				die "The EC2 Instance Metadata Service gave no signed instance identity document. Nothing was started."
			fi
			[ "$(aws_imds meta-data/iam/security-credentials/ role-name "$imds_token")" = 200 ] ||
				die "This instance has no instance profile: --attest aws needs the node role of deploy/aws. Nothing was started."
			role_name=$(head -n 1 "$LUCID_TMP/role-name" | tr -d ' \r\n')
			[[ $role_name =~ ^[A-Za-z0-9+=,.@_-]{1,64}$ ]] || die "This instance has no instance profile: --attest aws needs the node role of deploy/aws. Nothing was started."
			[ "$(aws_imds "meta-data/iam/security-credentials/$role_name" credentials.json "$imds_token")" = 200 ] ||
				die "The EC2 Instance Metadata Service gave no credentials of the instance profile. Nothing was started."
			key_id=$(jq -r '.AccessKeyId // empty' "$LUCID_TMP/credentials.json" 2>/dev/null) || key_id=""
			secret=$(jq -r '.SecretAccessKey // empty' "$LUCID_TMP/credentials.json" 2>/dev/null) || secret=""
			token=$(jq -r '.Token // empty' "$LUCID_TMP/credentials.json" 2>/dev/null) || token=""
			rm -f "$LUCID_TMP/credentials.json"
			if ! [[ $key_id =~ ^[A-Z0-9]{16,128}$ && -n $secret && $token =~ ^[A-Za-z0-9+/=]+$ ]]; then
				die "The instance profile's credentials do not read. Nothing was started."
			fi
			aws_region=$(jq -r '.region // empty' "$LUCID_TMP/document.json" 2>/dev/null) || aws_region=""
			[[ $aws_region =~ ^[a-z]{2}(-[a-z]+)+-[0-9]{1,2}$ ]] || die "The instance identity document does not read. Nothing was started."
			# Signature Version 4 of POST https://sts.<region>.amazonaws.com/ with the nonce in a signed header
			amz_date=$(date -u +%Y%m%dT%H%M%SZ)
			day=${amz_date:0:8}
			host="sts.$aws_region.amazonaws.com"
			canonical=$(printf 'POST\n/\n\ncontent-type:%s\nhost:%s\nx-amz-date:%s\nx-amz-security-token:%s\nx-lucid-join-nonce:%s\n\n%s\n%s' \
				"$form" "$host" "$amz_date" "$token" "$nonce" "content-type;host;x-amz-date;x-amz-security-token;x-lucid-join-nonce" \
				"$(printf '%s' "$body" | sha256sum | awk '{ print $1 }')")
			scope="$day/$aws_region/sts/aws4_request"
			to_sign=$(printf 'AWS4-HMAC-SHA256\n%s\n%s\n%s' "$amz_date" "$scope" "$(printf '%s' "$canonical" | sha256sum | awk '{ print $1 }')")
			k=$(hmac256 "key:AWS4$secret" "$day")
			k=$(hmac256 "hexkey:$k" "$aws_region")
			k=$(hmac256 "hexkey:$k" sts)
			k=$(hmac256 "hexkey:$k" aws4_request)
			sig=$(hmac256 "hexkey:$k" "$to_sign")
			[[ $sig =~ ^[0-9a-f]{64}$ ]] || die "The proof of the join nonce could not be signed (openssl). Nothing was started."
			pkcs7=$(tr -d ' \r\n' <"$LUCID_TMP/rsa2048")
			doc=$(base64 -w0 <"$LUCID_TMP/document.json")
			[[ $pkcs7 =~ ^[A-Za-z0-9+/]+=*$ ]] || die "The instance identity signature does not read. Nothing was started."
			jq -n --arg nonce "$nonce" --arg doc "$doc" --arg pkcs7 "$pkcs7" --arg date "$amz_date" --arg token "$token" \
				--arg auth "AWS4-HMAC-SHA256 Credential=$key_id/$scope, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token;x-lucid-join-nonce, Signature=$sig" \
				--arg role "$role" --arg region "$region" --arg address "$1" --rawfile csr "$LUCID_TMP/node.csr" \
				'{attestation: {provider: "aws", nonce: $nonce, document: $doc, pkcs7: $pkcs7, sts: {date: $date, token: $token, authorization: $auth}}, role: $role, region: $region, address: $address, csr_pem: $csr}' >"$LUCID_TMP/join.json"
			;;
		gcp)
			local token
			status=$(curl -sS --max-time 10 --noproxy '*' -G -H 'Metadata-Flavor: Google' --data-urlencode "audience=$relay_url/v1/nodes/join?nonce=$nonce" \
				--data-urlencode format=full -o "$LUCID_TMP/identity.jwt" -w '%{http_code}' \
				"http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/identity") || status=000
			[ "$status" = 200 ] || die "The Compute Engine metadata server gave no identity token (HTTP $status): --attest gcp works only on a Compute Engine instance with a service account. Nothing was started."
			token=$(tr -d ' \r\n' <"$LUCID_TMP/identity.jwt")
			[[ $token =~ ^[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+$ ]] || die "The instance identity token does not read. Nothing was started."
			jq -n --arg nonce "$nonce" --arg token "$token" --arg role "$role" --arg region "$region" --arg address "$1" --rawfile csr "$LUCID_TMP/node.csr" \
				'{attestation: {provider: "gcp", nonce: $nonce, token: $token}, role: $role, region: $region, address: $address, csr_pem: $csr}' >"$LUCID_TMP/join.json"
			;;
		esac
	}
	# node_join: the one-time code (or the file), or the attestation (--attest), to the relay's nodes port, the answer
	# kept in $LUCID_TMP/answer.json, the node certificate and key in $NODE_ETC.
	node_join() {
		local code="" ca_text="" f_role f_region status why address
		if [ -n "$attest" ]; then
			[ -n "$relay_url" ] && [ -n "$ca_file" ] && [ -f "$ca_file" ] && [ -n "$region" ] || die "$W_NODE_ATTEST"
			ca_text=$(cat "$ca_file")
		elif [ -f "$join" ]; then
			f_role=$(jq -r '.role // empty' "$join" 2>/dev/null) || f_role=""
			f_region=$(jq -r '.region // empty' "$join" 2>/dev/null) || f_region=""
			code=$(jq -r '.code // empty' "$join" 2>/dev/null) || code=""
			relay_url=$(jq -r '.relay // empty' "$join" 2>/dev/null) || relay_url=""
			ca_text=$(jq -r '.ca_pem // empty' "$join" 2>/dev/null) || ca_text=""
			[ "$(jq -r '.v // empty' "$join" 2>/dev/null)" = 1 ] || die "$W_NODE_FILE"
			[ "$f_role" = "$role" ] || die "$W_NODE_FILE"
			if [ -z "$region" ]; then region=$f_region; fi
			[ "$f_region" = "$region" ] || die "$W_NODE_FILE"
			[ -n "$ca_text" ] || die "$W_NODE_FILE"
		else
			code=$join
			[ -n "$relay_url" ] && [ -n "$ca_file" ] && [ -f "$ca_file" ] || die "$W_NODE_CODE"
			ca_text=$(cat "$ca_file")
		fi
		if [ -z "$attest" ]; then [[ $code =~ ^lj1-[0-9a-f]{32}$ ]] || die "$W_NODE_FILE"; fi
		local url_re='^https://[][A-Za-z0-9.:-]+$'
		if [ -n "$attest" ]; then [[ $relay_url =~ $url_re ]] || die "$W_NODE_ATTEST"; else [[ $relay_url =~ $url_re ]] || die "$W_NODE_CODE"; fi
		[ -n "$region" ] || die "$W_NODE_REGION"
		mkdir -p "$P$NODE_ETC" "$P$NODE_OPT"
		chmod 0700 "$P$NODE_ETC"
		printf '%s\n' "$ca_text" | put "$NODE_ETC/ca.crt" 0644 root:root
		if [ "$role" = media ]; then address="wss://$host:$sfu_port"; else address=$host; fi
		openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=lucid-node" -keyout "$P$NODE_ETC/node.key" -out "$LUCID_TMP/node.csr" 2>/dev/null
		chmod 0600 "$P$NODE_ETC/node.key"
		# An attested join the relay refuses for now only (the cloud shows the instance as not running while an
		# extension or another operation updates it, or the relay could not reach the cloud or its signer: 503) is
		# asked again with a new nonce, up to 10 tries 15 s apart. A code is single-use: one try.
		local try=1 tries=1
		if [ -n "$attest" ]; then tries=10; fi
		while :; do
			if [ -n "$attest" ]; then
				node_attest "$address"
			else
				jq -n --arg code "$code" --arg role "$role" --arg region "$region" --arg address "$address" --rawfile csr "$LUCID_TMP/node.csr" \
					'{code: $code, role: $role, region: $region, address: $address, csr_pem: $csr}' >"$LUCID_TMP/join.json"
			fi
			status=$(curl -sS --max-time 60 --proto =https --cacert "$P$NODE_ETC/ca.crt" -H 'Content-Type: application/json' \
				--data-binary @"$LUCID_TMP/join.json" -o "$LUCID_TMP/answer.json" -w '%{http_code}' "$relay_url/v1/nodes/join") || status=000
			rm -f "$LUCID_TMP/join.json"
			[ "$status" != 200 ] || break
			why=$(jq -r '.error // empty' "$LUCID_TMP/answer.json" 2>/dev/null) || why=""
			if [ "$try" -lt "$tries" ] && { [ "$status" = 503 ] || { [ "$status" = 403 ] && [ "$why" = "this instance is not running" ]; }; }; then
				say "The relay did not take this node yet (HTTP $status): ${why:-no answer}. Trying again in 15 s (try $try of $tries)."
				sleep 15
				try=$((try + 1))
				continue
			fi
			die "The relay did not take this node (HTTP $status): ${why:-no answer}. Nothing was started."
		done
		jq -r '.cert_pem + .chain_pem' "$LUCID_TMP/answer.json" | put "$NODE_ETC/node.crt" 0644 root:root
		jq -n --arg relay "$relay_url" --arg role "$role" --arg region "$region" --arg node "$(jq -r .node "$LUCID_TMP/answer.json")" \
			--arg service "$node_service" --arg control "$node_control" \
			'{relay: $relay, role: $role, region: $region, node: $node, service: $service, control: $control}' |
			put "$NODE_ETC/node.json" 0644 root:root
		say "Node $(jq -r .node "$LUCID_TMP/answer.json") joined region $region as a $role node; it serves once its first health report reaches the relay."
	}
	node_media() {
		local arch_dpkg sha have tarball key secret max addr pw master rtls
		local -a sentinels=()
		[ -n "$host" ] && [ -f "$tls_cert" ] && [ -f "$tls_key" ] || die "$W_NODE_TLS"
		node_apt ca-certificates curl jq openssl caddy
		node_service=livekit
		node_join
		key=$(jq -r '.media.api_key // empty' "$LUCID_TMP/answer.json")
		secret=$(jq -r '.media.api_secret // empty' "$LUCID_TMP/answer.json")
		max=$(jq -r '.media.max_participants // 100' "$LUCID_TMP/answer.json")
		addr=$(jq -r '.media.redis.address // empty' "$LUCID_TMP/answer.json")
		pw=$(jq -r '.media.redis.password // empty' "$LUCID_TMP/answer.json")
		master=$(jq -r '.media.redis.sentinel_master // empty' "$LUCID_TMP/answer.json")
		rtls=$(jq -r 'if .media.redis.tls == true then "yes" else "" end' "$LUCID_TMP/answer.json")
		mapfile -t sentinels < <(jq -r '.media.redis.sentinel_addresses // [] | .[]' "$LUCID_TMP/answer.json")
		for v in "$key" "$secret" "$max" "$host"; do yaml_ok "$v" || die "The relay's answer does not read. Nothing was started."; done
		for v in "$addr" "$pw" "$master" "${sentinels[@]}"; do [ -z "$v" ] || yaml_ok "$v" || die "The relay's answer does not read. Nothing was started."; done
		[ -n "$addr" ] || [ -n "$master" ] || die "The relay's answer does not read. Nothing was started."
		case "$(dpkg --print-architecture 2>/dev/null || echo amd64)" in
		amd64) arch_dpkg=amd64; sha=$LIVEKIT_SHA256_AMD64 ;;
		arm64) arch_dpkg=arm64; sha=$LIVEKIT_SHA256_ARM64 ;;
		*) die "LiveKit is published for amd64 and arm64 only." ;;
		esac
		have=$({ "$P/usr/local/bin/livekit-server" --version 2>/dev/null || true; } | awk '{ print $NF }')
		if [ "$have" != "$LIVEKIT_VERSION" ]; then
			tarball="livekit_${LIVEKIT_VERSION}_linux_${arch_dpkg}.tar.gz"
			curl -fsSL --proto =https -o "$LUCID_TMP/$tarball" "https://github.com/livekit/livekit/releases/download/v${LIVEKIT_VERSION}/${tarball}"
			[ "$(sha256sum "$LUCID_TMP/$tarball" | awk '{ print $1 }')" = "$sha" ] || die "$tarball does not match its pinned SHA-256. Nothing was installed."
			tar -xzf "$LUCID_TMP/$tarball" -C "$LUCID_TMP" livekit-server
			install -m 0755 "$LUCID_TMP/livekit-server" "$P/usr/local/bin/livekit-server"
		fi
		getent passwd livekit >/dev/null 2>&1 || useradd --system --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin livekit
		mkdir -p "$P/etc/livekit"
		chmod 0750 "$P/etc/livekit"
		chown root:livekit "$P/etc/livekit"
		{
			say "# LiveKit, one node of region $region's cluster. Written by the Lucid relay installer; run it again to change it."
			say "port: 7880"
			say "bind_addresses: [\"127.0.0.1\"]"
			say "prometheus_port: 6789"
			say "region: $region"
			say "rtc:"
			say "  tcp_port: 7881"
			say "  port_range_start: 50000"
			say "  port_range_end: 60000"
			if [ -n "$external" ]; then say "  node_ip: ${external%%/*}"; say "  use_external_ip: false"; else say "  use_external_ip: true"; fi
			say "redis:"
			if [ -n "$master" ]; then
				say "  sentinel_master_name: $master"
				say "  sentinel_addresses:"
				for v in "${sentinels[@]}"; do say "    - $v"; done
				if [ -n "$pw" ]; then say "  sentinel_password: $pw"; fi
			else
				say "  address: $addr"
				# A managed Redis that takes TLS only (Azure Managed Redis on 10000, SC-1d).
				if [ -n "$rtls" ]; then say "  use_tls: true"; fi
			fi
			if [ -n "$pw" ]; then say "  password: $pw"; fi
			say "keys:"
			say "  $key: $secret"
			say "room:"
			say "  auto_create: true"
			say "  empty_timeout: 300"
			say "  departure_timeout: 20"
			say "  max_participants: $max"
			say "# SC-1 P25: the relay picks the region, LiveKit places each room on the node of this cluster with the fewest"
			say "# rooms among those under 90 percent system load; a draining node (stop signal sent) takes no new room."
			say "node_selector:"
			say "  kind: sysload"
			say "  sysload_limit: 0.9"
			say "  sort_by: rooms"
			say "turn:"
			say "  enabled: false"
			say "logging:"
			say "  level: info"
		} | put /etc/livekit/livekit.yaml 0640 root:livekit
		put /etc/systemd/system/livekit.service 0644 root:root <<'EOF'
[Unit]
Description=LiveKit media node for Lucid Meet calls (one node of its region's cluster)
After=network-online.target
Wants=network-online.target

[Service]
User=livekit
Group=livekit
ExecStart=/usr/local/bin/livekit-server --config /etc/livekit/livekit.yaml
# A drained node exits 0 and stays stopped; a crash restarts it.
Restart=on-failure
RestartSec=2
TimeoutStopSec=30
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
LimitNOFILE=65536

[Install]
WantedBy=multi-user.target
EOF
		# Caddy runs as caddy: under umask 077 the folder would be root's alone and Caddy could not read the pair.
		mkdir -p "$P/etc/caddy/lucid-sfu"
		chmod 0750 "$P/etc/caddy/lucid-sfu"
		chown root:caddy "$P/etc/caddy/lucid-sfu"
		put /etc/caddy/lucid-sfu/sfu.crt 0644 root:caddy <"$tls_cert"
		put /etc/caddy/lucid-sfu/sfu.key 0640 root:caddy <"$tls_key"
		put /etc/caddy/Caddyfile 0644 root:root <<EOF
# lucid-sfu: written by the Lucid relay installer (media node of region $region)
{
	admin off
	auto_https disable_redirects
}
$host:$sfu_port {
	tls /etc/caddy/lucid-sfu/sfu.crt /etc/caddy/lucid-sfu/sfu.key
	reverse_proxy 127.0.0.1:7880
}
EOF
		node_agent
		systemctl daemon-reload
		systemctl enable livekit caddy "$AGENT.timer"
		systemctl restart livekit caddy "$AGENT.timer"
		say "Done. Media node wss://$host:$sfu_port in region $region. Open TCP $sfu_port, TCP 7881 and UDP 50000 to 60000 to the people of this region; keep TCP 6789 (metrics) closed."
	}
	node_turn() {
		local secret
		[ -n "$host" ] && [ -f "$tls_cert" ] && [ -f "$tls_key" ] || die "$W_NODE_TLS"
		node_apt ca-certificates curl jq openssl coturn
		node_service=coturn
		node_join
		secret=$(jq -r '.turn.secret // empty' "$LUCID_TMP/answer.json")
		yaml_ok "$secret" || die "The relay's answer does not read. Nothing was started."
		mkdir -p "$P/etc/coturn/lucid"
		chmod 0750 "$P/etc/coturn/lucid"
		chown root:turnserver "$P/etc/coturn/lucid"
		put /etc/coturn/lucid/turn.crt 0644 turnserver:turnserver <"$tls_cert"
		put /etc/coturn/lucid/turn.key 0600 turnserver:turnserver <"$tls_key"
		turn_conf "$secret" "$host" /etc/coturn/lucid/turn.crt /etc/coturn/lucid/turn.key denied | put /etc/turnserver.conf 0640 root:turnserver
		if [ -f "$P/etc/default/coturn" ] && grep -q 'TURNSERVER_ENABLED' "$P/etc/default/coturn"; then
			sed -i 's/^#*TURNSERVER_ENABLED=.*/TURNSERVER_ENABLED=1/' "$P/etc/default/coturn"
		else
			say TURNSERVER_ENABLED=1 >>"$P/etc/default/coturn"
		fi
		node_agent
		systemctl daemon-reload
		systemctl enable coturn "$AGENT.timer"
		systemctl restart coturn "$AGENT.timer"
		say "Done. TURN node $host in region $region. Open UDP and TCP 3478, TCP 5349 and UDP 49160 to 49260."
	}
	node_redis() {
		local pw name="lucid-$region" me
		[ -f "$password_file" ] || die "$W_REDIS_PW"
		pw=$(tr -d ' \r\n' <"$password_file")
		[[ $pw =~ ^[A-Za-z0-9._+=/-]{16,}$ ]] || die "$W_REDIS_PW"
		[ -n "$external" ] || die "Pass --external-ip <this host's address on the region's network>."
		me=${external%%/*}
		if [ -n "$replica_of" ] && ! [[ $replica_of =~ ^[0-9A-Fa-f.:]+$ ]]; then die "$W_USAGE"; fi
		node_apt redis-server redis-sentinel
		put /etc/redis/lucid.conf 0640 redis:redis <<EOF
# Redis for region $region's LiveKit cluster (SC-1 P26). Written by the Lucid relay installer.
bind 127.0.0.1 $me
protected-mode yes
requirepass $pw
masterauth $pw
replica-announce-ip $me
$( [ -n "$replica_of" ] && printf 'replicaof %s 6379\n' "$replica_of")
EOF
		if ! grep -q '^include /etc/redis/lucid.conf' "$P/etc/redis/redis.conf" 2>/dev/null; then
			say "include /etc/redis/lucid.conf" >>"$P/etc/redis/redis.conf"
		fi
		# Sentinel rewrites its own file; ours is written once, then left to it.
		if ! grep -q "^sentinel monitor $name " "$P/etc/redis/sentinel.conf" 2>/dev/null; then
			put /etc/redis/sentinel.conf 0640 redis:redis <<EOF
# Sentinel for region $region's Redis (SC-1 P26). Written by the Lucid relay installer; Sentinel keeps it current.
port 26379
bind 127.0.0.1 $me
sentinel announce-ip $me
requirepass $pw
sentinel sentinel-pass $pw
sentinel monitor $name ${replica_of:-$me} 6379 2
sentinel auth-pass $name $pw
sentinel down-after-milliseconds $name 5000
sentinel failover-timeout $name 60000
sentinel parallel-syncs $name 1
EOF
		fi
		systemctl daemon-reload
		systemctl enable redis-server redis-sentinel
		systemctl restart redis-server redis-sentinel
		say "Done. Redis and Sentinel ($name) on $me for region $region. Open TCP 6379 and 26379 to this region's media nodes and the other Redis hosts only."
		say "Run this on three hosts (the first without --replica-of, the other two with --replica-of $me) and add to relay.json:"
		say "  \"media_pools\": {\"$region\": {\"sentinel_master\": \"$name\", \"sentinel_addresses\": [\"<host 1>:26379\", \"<host 2>:26379\", \"<host 3>:26379\"], \"password_file\": \"/etc/lucid-meet/redis-$region.pw\"}}"
	}
	node_uninstall() {
		local u
		for u in "$AGENT.timer" "$AGENT.service" livekit.service; do
			systemctl disable --now "$u" 2>/dev/null || true
			rm -f "$P/etc/systemd/system/$u"
		done
		case "$role" in
		media) systemctl disable --now caddy 2>/dev/null || true; rm -f "$P/etc/livekit/livekit.yaml" "$P/etc/caddy/lucid-sfu/sfu.key" ;;
		turn) systemctl disable --now coturn 2>/dev/null || true; rm -f "$P/etc/turnserver.conf"; rm -rf "$P/etc/coturn/lucid" ;;
		redis) systemctl disable --now redis-sentinel redis-server 2>/dev/null || true ;;
		esac
		rm -f "$P$NODE_OPT/$AGENT"
		if [ "$purge" = 1 ]; then rm -rf "$P$NODE_ETC" "$P$NODE_OPT"; fi
		systemctl daemon-reload 2>/dev/null || true
		say "Removed the $role node's services. Remove the node in the Admin Console too (Drain, then Remove), so its certificate is revoked."
	}
	if [ "$role" != relay ]; then
		if [ "$action" = uninstall ]; then
			node_uninstall
			return 0
		fi
		[ -n "$region" ] || [ "$role" != redis ] || die "$W_NODE_REGION"
		if [ -n "$attest" ]; then
			[ -z "$join" ] || die "$W_NODE_BOTH"
			case "$attest" in
			azure | aws | gcp) ;;
			*) die "Unknown --attest provider $attest: this installer attests Azure, AWS and Google Cloud instances (--attest azure, aws or gcp). Use --join with a code from the Admin Console elsewhere." ;;
			esac
		fi
		node_os
		LUCID_TMP=$(mktemp -d)
		case "$role" in
		media | turn)
			[ -n "$join$attest" ] || die "$W_NODE_JOIN"
			if [ "$role" = media ]; then node_media; else node_turn; fi
			;;
		redis) node_redis ;;
		esac
		return 0
	fi

	# ================= uninstall (5.8) =================
	if [ "$action" = uninstall ]; then
		if [ -x "$P$PROG" ] && [ -f "$P$STATE/fleet.json" ]; then
			local rc=0 i
			"$P$PROG" meet fleet leave --config "$ETC/relay.json" || rc=$?
			for i in $(seq 1 15); do
				[ -f "$P$STATE/fleet.json" ] || break
				sleep 1
			done
			if [ "$rc" = 0 ]; then say "The relay left the Admin Console."; else say "The console was not reached; the relay removed its link here. Remove it in the Admin Console too."; fi
		fi
		local u
		for u in "$UNIT.service" lucid-meet-turn-cert.path lucid-meet-turn-cert.service lucid-relay-firewall.service; do
			systemctl disable --now "$u" 2>/dev/null || true
			rm -f "$P/etc/systemd/system/$u"
		done
		rm -rf "$P/etc/systemd/system/$UNIT.service.d"
		rm -f "$P$PROG" "$P$PROG.new" "$P$MARKER" "$P$FW_FILE" "$P/etc/turnserver.conf"
		rm -rf "$P/etc/coturn/lucid"
		if [ -f "$P/etc/default/coturn" ]; then
			sed -i 's/^#*TURNSERVER_ENABLED=.*/TURNSERVER_ENABLED=0/' "$P/etc/default/coturn"
		fi
		systemctl stop coturn 2>/dev/null || true
		systemctl daemon-reload 2>/dev/null || true
		if [ "$purge" = 1 ]; then
			rm -rf "$P$ETC" "$P$STATE" "$P$OPT"
			if [ ! -f "$P/etc/lucid-relay/deployed-by" ]; then
				rm -f "$P/etc/lucid-relay/lucid-console-kek.cred" "$P/etc/lucid-relay/seal-provider.json"
			fi
			userdel "$U" 2>/dev/null || true
			say "Removed the relay program and its services."
		else
			say "Removed the relay program and its services. Kept $ETC and $STATE; add --purge to delete them."
		fi
		return 0
	fi

	# ================= install =================
	# ---- the header, the profile and the program source (5.1, 2.3) ----
	if [ "$served" = 1 ]; then
		if [ -n "$profile" ] && [ "$profile" != "$hprofile" ]; then die "This console serves Standard relays only. Install a High relay from your release media."; fi
		profile=$hprofile
		[ "$profile" = standard ] || die "This console serves Standard relays only. Install a High relay from your release media."
	else
		console=$opt_console
		pins=$opt_pins
		[ -n "$binary" ] || die "Pass --binary <path> with the verified lucid-relay from your release media."
		[ -n "$console" ] || die "$W_USAGE"
	fi

	# ---- step 1: checks, all before any change ----
	local os_id os_ver
	os_id=$(. "$P/etc/os-release" 2>/dev/null && printf '%s' "${ID:-}") || true
	os_ver=$(. "$P/etc/os-release" 2>/dev/null && printf '%s' "${VERSION_ID:-}") || true
	case "$os_id $os_ver" in
	"debian 12" | "debian 13" | "ubuntu 22.04" | "ubuntu 24.04") ;;
	*) die "This installer supports Debian 12 or 13 and Ubuntu 22.04 or 24.04. This host is ${os_id:-unknown} ${os_ver:-}." ;;
	esac
	[ -d "$P/run/systemd/system" ] || die "This installer needs systemd."
	local host_arch
	host_arch=$(uname -m)
	if [ -n "$arch" ] && [ "$arch" != "$host_arch" ]; then die "This console hands out the relay program for $arch; this host is $host_arch."; fi
	if [ -n "$code_file" ]; then
		local st
		st=$(stat -L -c '%u %a' "$code_file" 2>/dev/null || true)
		if [ ! -f "$code_file" ] || [ -L "$code_file" ] || [ "$st" != "0 600" ]; then
			die "No terminal to read the enrollment code from. Run the command in an interactive shell, or pass --code-file <path> (owned by root, mode 600) and --admins."
		fi
	elif ! tty_ok; then
		die "No terminal to read the enrollment code from. Run the command in an interactive shell, or pass --code-file <path> (owned by root, mode 600) and --admins."
	fi
	if [ -z "$profile" ]; then
		tty_ok || die "No terminal to read the enrollment code from. Run the command in an interactive shell, or pass --code-file <path> (owned by root, mode 600) and --admins."
		local ans
		while :; do
			printf '%s' "Is this a government deployment? A yes uses the High security profile, which cannot be changed later. (yes or no) [yes]: " >/dev/tty
			IFS= read -r ans </dev/tty || ans=""
			case "$ans" in "" | yes | y | Yes | YES) profile=high; break ;; no | n | No | NO) profile=standard; break ;; esac
		done
	fi
	local d avail
	for d in /opt /var/lib; do
		avail=$({ df -Pk "$P$d" 2>/dev/null || true; } | awk 'NR == 2 { print $4 }')
		if [ -z "$avail" ] || [ "$avail" -lt 2097152 ]; then die "At least 2 GB must be free under /opt and /var/lib."; fi
	done
	local had_deploy=0
	[ -f "$P$ETC/deployed-by" ] && had_deploy=1
	local proto port proc
	while read -r proto port _ proc; do
		case "$proto/$port" in tcp/443 | tcp/5349 | tcp/3478 | udp/3478) ;; *) continue ;; esac
		if [ "$had_deploy" = 1 ] && { [ "$proc" = lucid-relay ] || [ "$proc" = turnserver ]; }; then continue; fi
		die "Port $port is already in use by $proc. Free it and run the command again."
	done < <(listeners)
	if [ -f "$P$ETC/relay.json" ] && [ "$had_deploy" = 0 ]; then
		die "This host already runs a relay that was installed by hand. Use Already installed in the Admin Console to join it."
	fi
	if [ -f "$P$ETC/profile.lock" ] && [ "$profile" = standard ]; then
		die "This host was installed with the $(tr -dc 'a-z' <"$P$ETC/profile.lock") profile. Uninstall with --purge to change it."
	fi
	if [ -n "$pki_dir" ]; then
		local f
		for f in ca.crt relay.crt relay.key; do
			[ -f "$pki_dir/$f" ] || die "The folder must hold ca.crt, relay.crt and a matching relay.key, and relay.crt must come from ca.crt."
		done
	fi
	if [ -n "$ca_file" ] && [ ! -f "$ca_file" ]; then die "The CA file must be a self-signed P-256 CA certificate (ca.crt), never its key."; fi
	# The verifier and public key come from trusted provisioning, never from a download.
	local verifier="$P/usr/local/libexec/lucid-relay-release.py" key="$P/etc/lucid-release/trusted.pem"
	local media="${LUCID_RELEASE_MEDIA:-$P/var/cache/lucid-release/meet}" pin previous=""
	local pin_file="$P/etc/lucid-release/meet.sha256"
	release_inputs() {
		local LC_ALL=C
		pin=""
		[[ -f $pin_file && ! -L $pin_file && -r $pin_file ]] || die "Provision the independently approved inventory SHA-256 at $pin_file (regular file)."
		# Only EOF after 64 hex digits and an optional LF is valid. Reject NUL and oversized files.
		if IFS= read -r -d '' -n 66 pin <"$pin_file" || ! [[ ${pin%$'\n'} =~ ^[0-9a-f]{64}$ ]]; then
			die "Invalid approved inventory SHA-256 at $pin_file. Supply 64 lowercase hex digits from independent approval."
		fi
		pin=${pin%$'\n'}
		[[ -f $verifier && ! -L $verifier && -s $verifier && -r $verifier ]] || die "Provision the trusted release verifier at $verifier separately."
		[[ -f $key && ! -L $key && -s $key && -r $key ]] || die "Provision the trusted public key at $key separately."
		[[ -d $media && ! -L $media ]] || die "Provide the signed release media directory at $media."
		command -v python3 >/dev/null && command -v openssl >/dev/null || die "Install Python 3 and OpenSSL before verifying the release."
		local -a inputs=(--key "$key" --profile "$profile" --pin "$pin" --media "$media")
		if [ -n "$binary" ]; then inputs+=(--binary "$binary"); fi
		python3 -I "$verifier" preflight "${inputs[@]}" || die "Release preflight failed. Use the matching trusted verifier with preflight support and check the public key, approved digest and signed media."
	}
	release_inputs
	# Every start runs the release check as $U, so it must read these too, not only root.
	local readable
	for readable in "$verifier" "$key" "$pin_file"; do
		if [ $((0$(stat -c %a "$readable") & 4)) = 0 ]; then
			say "Warning: the relay service user ($U) cannot read ${readable#"$P"}, which every relay start checks. Make it readable by all (0644)."
		fi
	done
	local -a trust=(--key "$key" --profile "$profile" --out "$P$OPT/releases")
	local legacy="" old_link=""
	if [ -L "$P$PROG" ]; then
		old_link=$(readlink "$P$PROG")
		# The start gate's check (signature, approval and files, not the host loader bytes), so a host
		# library update never blocks the repair this run makes.
		if ! previous=$(python3 -I "$verifier" current "${trust[@]}" --start); then
			say "The active release does not verify. This run replaces it; a failed start puts the old link back."
			previous=""
		fi
	elif [ -e "$P$PROG" ]; then
		# Installed before signed releases: keep a verified copy of that program as the restore point.
		legacy=$(python3 -I "$verifier" adopt "${trust[@]}") ||
			die "The relay program at $PROG is not a protected program file (root-owned, writable by no one else). Validate a restore point first."
		say "Adopting the relay program installed before signed releases (SHA-256 $legacy). Its copy in $OPT/legacy is the restore point."
	fi
	# Reruns (5.7).
	local mode=full
	if [ "$had_deploy" = 1 ] && [ -f "$P$STATE/fleet.json" ]; then
		local url inst
		url=$(enrolled_url)
		if [ "$url" != "$console" ]; then
			say "This relay belongs to another Admin Console (${url:-unknown}). Nothing was changed."
			return 1
		fi
		inst=$(installed_version)
		if [ -n "$version" ] && [ -n "$inst" ] && [ "$inst" != "$version" ] &&
			[ "$(printf '%s\n%s\n' "$inst" "$version" | sort -V | awk 'NR == 1')" = "$version" ]; then
			say "This host runs version $inst, newer than $version. Nothing was changed."
			return 1
		fi
		mode=update
	fi
	# Firewall detection (5.6), before any change (R2-L2).
	local fw_mode=write fw_kind_now="" fw_sig=""
	if [ "$no_fw" = 1 ]; then
		fw_mode=none
	else
		fw_kind_now=$(fw_kind)
		if [ -n "$fw_kind_now" ]; then fw_mode=exists; fi
		if [ "$fw_mode" = write ]; then
			local others
			others=$(other_listeners)
			if [ -n "$others" ] && [ "$fw_force" = 0 ]; then
				die "Other services listen on this host: $others. The firewall would close them. Run again with --firewall-force to close them, or --no-firewall and open $PORT_WORDS yourself."
			fi
		fi
		fw_sig=$(fw_state)
	fi

	LUCID_TMP=$(mktemp -d)

	# ---- step 2: packages ----
	local -a pkgs=(ca-certificates curl nftables coturn openssl)
	if [ "$(systemd-detect-virt 2>/dev/null || true)" = kvm ]; then pkgs+=(qemu-guest-agent); fi
	DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get -o Dpkg::Options::=--force-confold update
	DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=a apt-get -o Dpkg::Options::=--force-confold install -y --no-install-recommends "${pkgs[@]}"

	# ---- step 3: user and folders ----
	if ! getent passwd "$U" >/dev/null 2>&1; then
		useradd --system --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin "$U"
	fi
	mkdir -p "$P$OPT" "$P$ETC" "$P$STATE/pki"
	chmod 0755 "$P$OPT"; chown root:root "$P$OPT"
	chmod 0750 "$P$ETC"; chown "root:$U" "$P$ETC"
	chmod 0750 "$P$STATE"; chown "$U:$U" "$P$STATE"
	chmod 0700 "$P$STATE/pki"; chown "$U:$U" "$P$STATE/pki"
	if [ "$had_deploy" = 0 ] || [ "$(cat "$P$ETC/deployed-by")" != installed ]; then
		say installing | put "$ETC/deployed-by" 0640 "root:$U"
	fi
	if [ "$profile" = high ] && [ ! -f "$P$ETC/profile.lock" ]; then
		say high | put "$ETC/profile.lock" 0644 root:root
	fi

	# ---- step 4: the program ----
	local new="$binary" got staged="$P$OPT/releases/$pin/lucid-relay"
	if [ -z "$new" ]; then
		if [ -n "$previous" ] && [ "$(sha256sum "$P$PROG" | awk '{ print $1 }')" = "$sha" ]; then
			new="$P$OPT/releases/$previous/lucid-relay"
		elif [ -n "$legacy" ] && [ "$legacy" = "$sha" ]; then
			new="$P$OPT/legacy/$legacy/lucid-relay"
		else
			new="$LUCID_TMP/lucid-relay"
			curl -fsS --proto =https -k --pinnedpubkey "$pins" -o "$new" "$console/fleet/v1/install/lucid-relay?e=$enrollment"
		fi
	fi
	got=$(sha256sum "$new" | awk '{ print $1 }')
	if [ -n "$binary" ]; then say "Relay program SHA-256: $got. It must match your release notes."; fi
	if [ -n "$sha" ] && [ "$got" != "$sha" ]; then die "The downloaded relay program does not match SHA-256 $sha. Nothing was installed."; fi
	python3 -I "$verifier" stage "${trust[@]}" --pin "$pin" --media "$media" --binary "$new"
	# The installer marker (R2-M1): only a served header with an enrollment id, and no --binary.
	if [ "$served" = 1 ] && [ -n "$enrollment" ] && [ -z "$binary" ] && [ "$mode" = full ]; then
		rm -f "$P$MARKER"
		LUCID_RM_MARKER="$P$MARKER"
		(set -o noclobber; printf '{"enrollment": "%s", "sha256": "%s", "at": %s}\n' "$enrollment" "$sha" "$(date +%s)" >"$P$MARKER")
		chmod 0600 "$P$MARKER"
		chown root:root "$P$MARKER"
	fi

	# ---- step 5: TURN secret ----
	if [ ! -f "$P$ETC/turn.secret" ]; then
		od -An -N32 -tx1 /dev/urandom | tr -d ' \n' | put "$ETC/turn.secret" 0640 "root:$U"
	fi

	# ---- step 6: sealing (kept on rerun) ----
	if [ ! -f "$P/etc/systemd/system/$UNIT.service.d/lucid-console-seal.conf" ]; then
		"$staged" console seal-setup --role relay --service "$UNIT" --state "$STATE"
	fi

	# ---- step 7: own certificate or the organization CA ----
	ca_id() { openssl x509 -in "$1" -noout -pubkey | openssl pkey -pubin -outform DER | sha256sum | awk '{ print "m_" substr($1, 1, 32) }'; }
	if [ -n "$pki_dir" ]; then
		local cpub kpub
		cpub=$(openssl x509 -in "$pki_dir/relay.crt" -noout -pubkey 2>/dev/null || true)
		kpub=$(openssl pkey -in "$pki_dir/relay.key" -pubout 2>/dev/null || true)
		if [ -z "$cpub" ] || [ "$cpub" != "$kpub" ] || ! openssl verify -CAfile "$pki_dir/ca.crt" "$pki_dir/relay.crt" >/dev/null 2>&1; then
			die "The folder must hold ca.crt, relay.crt and a matching relay.key, and relay.crt must come from ca.crt."
		fi
		mkdir -p "$P$STATE/pki/placed"
		chmod 0700 "$P$STATE/pki/placed"
		put "$STATE/pki/ca.crt" 0644 "$U:$U" <"$pki_dir/ca.crt"
		put "$STATE/pki/placed/relay.crt" 0644 "$U:$U" <"$pki_dir/relay.crt"
		put "$STATE/pki/placed/relay.key" 0600 "$U:$U" <"$pki_dir/relay.key"
		if [ -f "$pki_dir/crl.pem" ]; then put "$STATE/pki/crl-root.pem" 0644 "$U:$U" <"$pki_dir/crl.pem"; fi
		chown "$U:$U" "$P$STATE/pki/placed"
		ln -sfn placed "$P$STATE/pki/current.new"
		mv -Tf "$P$STATE/pki/current.new" "$P$STATE/pki/current"
		say "Organization CA on this host: $(ca_id "$pki_dir/ca.crt")."
	elif [ -n "$ca_file" ]; then
		local ctext
		ctext=$(openssl x509 -in "$ca_file" -noout -text 2>/dev/null || true)
		if ! grep -q 'CA:TRUE' <<<"$ctext" || ! grep -Eq 'prime256v1|P-256' <<<"$ctext" ||
			! openssl verify -CAfile "$ca_file" "$ca_file" >/dev/null 2>&1 || grep -q 'PRIVATE KEY' "$ca_file"; then
			die "The CA file must be a self-signed P-256 CA certificate (ca.crt), never its key."
		fi
		put "$STATE/pki/ca.crt" 0644 "$U:$U" <"$ca_file"
		say "Organization CA on this host: $(ca_id "$ca_file")."
	fi

	# ---- step 8: enroll (5.9: the program reads the code from the terminal or the file) ----
	if [ "$mode" = full ]; then
		systemctl stop "$UNIT" 2>/dev/null || true
		rm -f "$P$STATE/fleet-pending.json"
		local pki=console
		[ -n "$pki_dir" ] && pki=own
		local -a eargs=(meet enroll "$console" --config "$ETC/relay.json" --deploy linux --profile "$profile" --pki "$pki")
		[ -n "$admins" ] && eargs+=(--admins "$admins")
		[ -n "$host" ] && eargs+=(--host "$host")
		[ -n "$turn_host" ] && eargs+=(--turn-host "$turn_host")
		rm -f "$P$RUN_ENV"
		if [ -n "$code_file" ]; then
			eargs+=(--code-file "$code_file")
			if tty_ok; then
				"$staged" "${eargs[@]}" </dev/tty >/dev/tty 2>&1 || exit 1
			else
				"$staged" "${eargs[@]}" </dev/null || exit 1
			fi
		else
			"$staged" "${eargs[@]}" </dev/tty >/dev/tty 2>&1 || exit 1
		fi
		rm -f "$P$MARKER"
		LUCID_RM_MARKER=""
		# The program writes relay.json owner-only; the relay service reads it as its own user.
		if [ -f "$P$ETC/relay.json" ]; then chown "root:$U" "$P$ETC/relay.json" && chmod 0640 "$P$ETC/relay.json"; fi
		# SC-1 2.5: the relay's region (it places calls on that region's media pool), once
		if [ -n "$region" ] && [ -f "$P$ETC/relay.json" ] && grep -q '":' "$P$ETC/relay.json" && ! grep -q '"region"' "$P$ETC/relay.json"; then
			sed -i "0,/{/s//{\"region\": \"$region\", /" "$P$ETC/relay.json"
		fi
		# The enroll ran as root, so its lock file is root's; the relay takes the same lock at every start.
		if [ -e "$P$STATE/fleet.lock" ]; then chown "$U:$U" "$P$STATE/fleet.lock"; fi
		read_env "$RUN_ENV" || die "The relay program does not run on this host: $RUN_ENV is missing"
		printf 'HOST=%s\nTURN_HOST=%s\nCLIENTS=%s\nPKI=%s\n' "$d_host" "$d_turn" "$d_clients" "$d_pki" | put "$ETC/deploy.env" 0640 "root:$U"
		rm -f "$P$RUN_ENV"
	else
		read_env "$ETC/deploy.env" || true
	fi
	# MR-1 2.5: the cluster witness URL and the cluster client key are the relay's alone (it refuses a link or wider modes)
	for f in "$ETC/cluster-witness.url" "$ETC/relay-client.key"; do
		if [ -f "$P$f" ] && [ ! -L "$P$f" ]; then chown "$U:$U" "$P$f" && chmod 0600 "$P$f"; fi
	done
	[ -n "$d_host" ] || d_host=$host
	[ -n "$d_turn" ] || d_turn=${turn_host:-$d_host}

	# ---- step 9: coturn ----
	local peers=allowed
	if [ "$fw_mode" != write ]; then peers=denied; fi
	turn_conf "$(cat "$P$ETC/turn.secret")" "$d_host" /etc/coturn/lucid/turn.crt /etc/coturn/lucid/turn.key "$peers" |
		put /etc/turnserver.conf 0640 root:turnserver
	if [ "$peers" = denied ]; then
		say "This installer did not write a firewall here, so TURN may not relay to this host's own addresses. Calls between two people who both need TURN fail until you open UDP 49160 to 49260 toward $(host_addrs | paste -sd, - | sed 's/,/, /g') in your firewall and run again with --allow-peer for those addresses."
	fi
	if [ -f "$P/etc/default/coturn" ] && grep -q 'TURNSERVER_ENABLED' "$P/etc/default/coturn"; then
		sed -i 's/^#*TURNSERVER_ENABLED=.*/TURNSERVER_ENABLED=1/' "$P/etc/default/coturn"
	else
		say TURNSERVER_ENABLED=1 >>"$P/etc/default/coturn"
	fi
	mkdir -p "$P/etc/coturn/lucid"
	chmod 0750 "$P/etc/coturn/lucid"
	chown root:turnserver "$P/etc/coturn/lucid"
	put /etc/systemd/system/lucid-meet-turn-cert.path 0644 root:root <<'EOF'
[Unit]
Description=Lucid Meet TURN certificate copy (watch)

[Path]
PathChanged=/var/lib/lucid-meet/pki/current
PathModified=/var/lib/lucid-meet/pki
Unit=lucid-meet-turn-cert.service

[Install]
WantedBy=multi-user.target
EOF
	put /etc/systemd/system/lucid-meet-turn-cert.service 0644 root:root <<'EOF'
[Unit]
Description=Lucid Meet TURN certificate copy
ConditionPathExists=/var/lib/lucid-meet/pki/current/relay.crt

[Service]
Type=oneshot
ExecStart=/usr/bin/install -m 0644 -o turnserver -g turnserver /var/lib/lucid-meet/pki/current/relay.crt /etc/coturn/lucid/turn.crt
ExecStart=/usr/bin/install -m 0600 -o turnserver -g turnserver /var/lib/lucid-meet/pki/current/relay.key /etc/coturn/lucid/turn.key
ExecStart=/usr/bin/systemctl try-restart coturn
EOF

	# ---- step 10: the relay unit ----
	# The start gate checks the release's signature, approval and files, never the host loader bytes,
	# so a host library update (glibc) never stops the relay from starting (docs/meet-release-runbook.md).
	if [ -n "$legacy" ]; then
		if [ -f "$P/etc/systemd/system/$UNIT.service" ] && [ ! -e "$P/etc/systemd/system/$UNIT.service.legacy" ]; then
			cp -p "$P/etc/systemd/system/$UNIT.service" "$P/etc/systemd/system/$UNIT.service.legacy"
		elif [ ! -e "$P/etc/systemd/system/$UNIT.service" ]; then
			LUCID_UNIT_WAS_NEW=1
		fi
		# Armed before the unit is replaced: until step 12 arms the full rollback, a failure restores it.
		LUCID_UNIT_RESTORE="$P/etc/systemd/system/$UNIT.service"
	fi
	put "/etc/systemd/system/$UNIT.service" 0644 root:root <<EOF
[Unit]
Description=Lucid Meeting Hub relay
After=network-online.target
Wants=network-online.target

[Service]
User=lucid-meet
ExecStartPre=/usr/bin/python3 -I /usr/local/libexec/lucid-relay-release.py current --start --key /etc/lucid-release/trusted.pem --profile $profile --out /opt/lucid-meet/releases --pin-file /etc/lucid-release/meet.sha256
ExecStart=/opt/lucid-meet/lucid-relay meet --config /etc/lucid-meet/relay.json
TimeoutStopSec=30
Restart=on-failure
RestartSec=2
RestartPreventExitStatus=78
# MR-1 2.5: a cluster node exits 0 after a promotion or demotion to start again in its new role
RestartForceExitStatus=0
AmbientCapabilities=CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_BIND_SERVICE
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
StateDirectory=lucid-meet
StateDirectoryMode=0750

[Install]
WantedBy=multi-user.target
EOF

	# ---- step 11: firewall (5.6) ----
	if [ "$fw_mode" = exists ]; then
		say "This host already has a firewall ($fw_kind_now). Open these ports in it: $PORT_WORDS."
	elif [ "$fw_mode" = write ]; then
		if [ "$(fw_state)" != "$fw_sig" ]; then
			die "The firewall on this host changed while installing, so no firewall table was written. Resolve it and run the command again; if the enrollment code was already used, make a new one in the Admin Console."
		fi
		local sshp ssh_rule="" from="any address"
		sshp=$(ssh_ports)
		if [ -n "$sshp" ]; then
			if [ -n "$ssh_from" ]; then
				from=$ssh_from
				if [[ $ssh_from == *:* ]]; then ssh_rule="ip6 saddr $ssh_from tcp dport { $sshp } accept"; else ssh_rule="ip saddr $ssh_from tcp dport { $sshp } accept"; fi
			else
				ssh_rule="tcp dport { $sshp } accept"
			fi
		fi
		put "$FW_FILE" 0644 root:root <<EOF
# Written by the Lucid relay installer. Loaded by lucid-relay-firewall.service; never edit nftables.conf for it.
table inet lucid_relay
delete table inet lucid_relay
table inet lucid_relay {
	chain input {
		type filter hook input priority 0; policy drop;
		ct state established,related accept
		ct state invalid drop
		iif lo ip daddr 127.0.0.0/8 accept
		iif lo ip6 daddr ::1 accept
		icmp type { echo-request, destination-unreachable } accept
		icmpv6 type { echo-request, destination-unreachable, packet-too-big, nd-neighbor-solicit, nd-neighbor-advert, nd-router-advert } accept
		meta pkttype broadcast udp sport 67 udp dport 68 accept
		ip6 saddr fe80::/10 udp sport 547 udp dport 546 accept
		$ssh_rule
		tcp dport { 443, 3478, 5349 } accept
		udp dport 3478 accept
		udp dport 49160-49260 accept
	}
}
EOF
		nft -c -f "$P$FW_FILE"
		put /etc/systemd/system/lucid-relay-firewall.service 0644 root:root <<'EOF'
[Unit]
Description=Lucid relay firewall table (inet lucid_relay)
After=nftables.service
PartOf=nftables.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/nft -f /etc/lucid-relay-firewall.nft
ExecStop=-/usr/sbin/nft delete table inet lucid_relay

[Install]
WantedBy=multi-user.target nftables.service
EOF
		systemctl daemon-reload
		systemctl enable lucid-relay-firewall.service
		systemctl restart lucid-relay-firewall.service
		if [ -n "$sshp" ]; then
			say "Firewall: SSH ($sshp) from $from; relay ports $PORT_WORDS; everything else closed. Local connections to this host's own public or LAN addresses follow the same rules; use 127.0.0.1 for other local services."
		else
			say "No SSH service found; the firewall allows no SSH."
		fi
	else
		say "This host already has a firewall (--no-firewall). Open these ports in it: $PORT_WORDS."
	fi

	# ---- step 12: start and wait ----
	systemctl daemon-reload
	systemctl enable coturn lucid-meet-turn-cert.path "$UNIT"
	python3 -I "$verifier" activate "${trust[@]}" --pin "$pin"
	if [ -n "$previous" ]; then
		LUCID_ROLLBACK=(python3 -I "$verifier" activate "${trust[@]}" --pin "$previous")
	elif [ -n "$legacy" ]; then
		LUCID_ROLLBACK=(restore_legacy "$P/etc/systemd/system/$UNIT.service" python3 -I "$verifier" restore "${trust[@]}" --legacy "$legacy")
		LUCID_UNIT_RESTORE=""
	elif [ -n "$old_link" ]; then
		LUCID_ROLLBACK=(ln -sfn "$old_link" "$P$PROG")
	else
		LUCID_ROLLBACK=(rm -f "$P$PROG")
	fi
	systemctl restart coturn lucid-meet-turn-cert.path "$UNIT"
	say "Starting the relay and joining the console..."
	local n out
	for n in $(seq 1 60); do
		if systemctl is-active --quiet "$UNIT" && out=$("$P$PROG" meet fleet status --config "$ETC/relay.json" --fingerprint 2>/dev/null) && [ -n "$out" ]; then
			say "Relay fingerprint: $out"
			say "In the Admin Console, check that it shows the same fingerprint, then press Confirm relay."
			python3 -I "$verifier" current "${trust[@]}" --pin-file "$P/etc/lucid-release/meet.sha256" >/dev/null
			say installed | put "$ETC/deployed-by" 0640 "root:$U"
			LUCID_ROLLBACK=()
			LUCID_UNIT_RESTORE=""
			rm -f "$P/etc/systemd/system/$UNIT.service.legacy"
			if [ "$mode" = update ]; then
				say "This relay already belongs to this Admin Console. Updated the program to ${version:-$(installed_version)} and restarted it."
			else
				say "Done. Relay https://$d_host on TCP 443; TURN $d_turn on UDP and TCP 3478, TCP 5349 and UDP 49160 to 49260."
			fi
			local quota
			quota=$(sed -n 's/.*"files_quota_gb"[[:space:]]*:[[:space:]]*\([0-9.]*\).*/\1/p' "$P$ETC/relay.json" 2>/dev/null | head -n 1) || quota=""
			say "Room for the files people share: ${quota:-20} GB (files_quota_gb in $ETC/relay.json; 20 GB when not set)."
			say "What to set up next (this script installs the relay only; the relay install guide, docs/relay-install.md, has each step):"
			say "  Calls of 9 or more people: the media server, with install-livekit.sh."
			say "  If a certificate server gives your people's devices their certificates: add this relay's address to its allowed relays (RELAY_IPS), then run install-signer.sh again."
			say "  Downloads of the Hub apps for your people: the download server, with install-files.sh and install-gate.sh."
			say "  Optional, a test bot that joins rooms: install-bot.sh."
			say "  Optional, live captions: install-captioner.sh."
			return 0
		fi
		if systemctl is-failed --quiet "$UNIT" 2>/dev/null && [ "$n" -gt 5 ]; then break; fi
		sleep 2
	done
	say "The relay did not join within 2 minutes. Last log lines:"
	journalctl -u "$UNIT" -n 30 --no-pager 2>/dev/null || true
	return 1
}
{ main "$@"; exit $?; }
