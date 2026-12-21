# shellcheck shell=bash disable=SC2154,SC2034,SC1090,SC1091
# Lucid relay installer body: Meeting Hub in Docker (contract AC-2b-D 5.5, 5.7 to 5.9). Standard only.
# The console serves this body after a 10-line header that sets the LUCID_ variables. Every step is
# inside main and the last line runs it, so a cut download runs nothing. The script never installs
# Docker, never writes a host firewall, and never reads the enrollment code: only the program does.
main() {
	set -euo pipefail
	umask 077

	# LUCID_DEPLOY_PREFIX roots every host file the script touches (the stub tests run it in a folder).
	local P="${LUCID_DEPLOY_PREFIX:-}"
	local console="${LUCID_CONSOLE:-}" pins="${LUCID_PINS:-}" version="${LUCID_VERSION:-}"
	local arch="${LUCID_ARCH:-}" sha="${LUCID_SHA256:-}" hprofile="${LUCID_PROFILE:-}" enrollment="${LUCID_ENROLLMENT:-}"

	# The base image digest is set by the release build, so it is part of this body's SHA-256 (M7).
	local DEBIAN_DIGEST='@DEBIAN_DIGEST@'
	local PRODUCT=meet D=/opt/lucid-relay-docker/meet LOCK=/run/lucid-relay-deploy.lock
	local ETC=/etc/lucid-meet STATE=/var/lib/lucid-meet
	local VOL_ETC=lucid-meet-etc VOL_STATE=lucid-meet-state PROJECT=lucid-meet
	local W_USAGE="Usage: install (the default) or uninstall [--purge]. Options: --profile high or standard, --admins <emails>, --host <name>, --turn-host <name>, --clients <CIDRs>, --pki-dir <folder>, --ca <file>, --root <file>, --code-file <path>, --external-ip <public>[/<private>], --allow-peer <CIDR>, --ssh-from <CIDR>, --no-firewall, --firewall-force, --binary <path>, --console <url>, --pins <pins>. Node roles (SC-1): --role relay, media, turn or redis, --region <name>, --join <code or file> or --attest azure, aws or gcp, --relay <url>, --tls-cert <file>, --tls-key <file>, --sfu-port <port>, --replica-of <address>, --password-file <file>."

	# Globals, so the exit trap still sees them after main returns.
	LUCID_TMP="" LUCID_RM_IMAGE=""
	LUCID_STOP=()
	cleanup() {
		if [ -n "${LUCID_RM_IMAGE:-}" ]; then docker image rm -f "$LUCID_RM_IMAGE" >/dev/null 2>&1 || true; fi
		if [ -n "${LUCID_TMP:-}" ]; then rm -rf "$LUCID_TMP"; fi
		if [ "${#LUCID_STOP[@]}" != 0 ]; then
			"${LUCID_STOP[@]}"
			printf '%s\n' 'Candidate stopped. Validate the previous image and restore point before restarting.' >&2
		fi
	}
	trap cleanup EXIT

	say() { printf '%s\n' "$*"; }
	die() { printf '%s\n' "$1" >&2; exit "${2:-1}"; }
	need() { [ "$1" -ge 2 ] || die "$W_USAGE"; }
	local SAFE_RE='^[][A-Za-z0-9._:,/@+=;-]*$'
	safe() { [[ $1 =~ $SAFE_RE ]]; }
	cidr_ok() { [[ $1 =~ ^[0-9A-Fa-f.:]+/[0-9]{1,3}$ ]]; }
	tty_ok() { (: </dev/tty) 2>/dev/null; }

	# ---- arguments (5.1) ----
	local action=install purge=0 profile="" admins="" host="" turn_host="" pki_dir="" ca_file="" code_file=""
	local external="" binary=""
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
		--binary) need $#; binary=$2; shift 2 ;;
		*) die "$W_USAGE" ;;
		esac
	done
	case "$profile" in "" | high | standard) ;; *) die "$W_USAGE" ;; esac
	if [ "$purge" = 1 ] && [ "$action" != uninstall ]; then die "$W_USAGE"; fi
	local v
	for v in "$admins" "$host" "$turn_host" "$relay_url" "$replica_of" "$sfu_port" "$attest"; do safe "$v" || die "$W_USAGE"; done
	case "$role" in relay | media | turn | redis) ;; *) die "$W_USAGE" ;; esac
	if [ "$role" = relay ] && [ -n "$join$attest$relay_url$tls_cert$tls_key$replica_of$password_file$region" ]; then die "$W_USAGE"; fi
	if [ "$role" = redis ] && [ -n "$attest" ]; then die "$W_USAGE"; fi
	if [ -n "$region" ] && ! [[ $region =~ ^[a-z0-9][a-z0-9-]{0,31}$ ]]; then die "$W_USAGE"; fi
	[[ $sfu_port =~ ^[0-9]{1,5}$ ]] && [ "$sfu_port" -ge 1 ] && [ "$sfu_port" -le 65535 ] || die "$W_USAGE"
	if [ -n "$external" ] && ! [[ $external =~ ^[0-9A-Fa-f.:]+(/[0-9A-Fa-f.:]+)?$ ]]; then die "$W_USAGE"; fi

	[ "$(id -u)" = 0 ] || die "Run this as root (sudo)."
	exec 9>"$P$LOCK"
	flock -n 9 || die "Another run of this installer is in progress. Wait for it to finish."
	if ! docker version >/dev/null 2>&1 || ! docker compose version >/dev/null 2>&1; then
		die "Install Docker Engine and its Compose plugin first."
	fi

	# ================= node roles (contract SC-1 2.2, 2.3, 2.5; P26) =================
	# The same roles as meet-linux.sh, each service in a container of a pinned image on the host's network (media
	# and TURN need their UDP ranges on the host's addresses), and the same node agent on the host (a systemd timer)
	# that signals the container. No firewall is written: the words say which ports to open.
	local NODE_ETC=/etc/lucid-node NODE_OPT=/opt/lucid-node ND=/opt/lucid-relay-docker/node AGENT=lucid-node-agent
	local node_service="" node_control=docker
	local LIVEKIT_IMAGE=livekit/livekit-server:v1.13.11@sha256:25cd902de7cacbd5f1f779f6a6ac1eae20ba8f56b0935934ce6b0ab80d1e3d20
	local CADDY_IMAGE=caddy:2.10.2@sha256:c3d7ee5d2b11f9dc54f947f68a734c84e9c9666c92c88a7f30b9cba5da182adb
	local COTURN_IMAGE=coturn/coturn:4.7.0@sha256:a00afb5b4890de4df22bbe70379c6b316685dffee297d53cac1271dcb91fab93
	local REDIS_IMAGE=redis:8.0.2@sha256:b43d2dcbbdb1f9e1582e3a0f37e53bf79038522ccffb56a25858969d7a9b6c11
	local W_NODE_JOIN="Pass --join with the join code or the join file from the Admin Console (Add capacity), or --attest azure, aws or gcp on an instance of the region's scale set, Auto Scaling group or managed instance group, --role media or turn and --region."
	local W_NODE_CODE="With a join code, also pass --relay <https address of the relay's nodes port> and --ca <the organization CA file>."
	local W_NODE_ATTEST="With --attest $attest, also pass --relay <https address of the relay's nodes port>, --ca <the organization CA file> and --region."
	local W_NODE_BOTH="Pass --join or --attest, not both: --join takes a code from the Admin Console, --attest joins a cloud instance of the region's group without one."
	local W_NODE_FILE="The join file is not one from the Admin Console, or it is for another role or region."
	local W_NODE_TLS="Pass --host <this node's DNS name> and --tls-cert and --tls-key: a publicly trusted certificate and key for it."
	local W_NODE_REGION="Pass --region <name> (lower-case letters, digits and hyphens)."
	local W_REDIS_PW="Pass --password-file <file> with the region's Redis password (the same file on every Redis host of the region)."
	# put <file> <mode>: stdin into a new host file, renamed into place.
	put() {
		local f="$P$1" t
		t="$(dirname "$f")/.$(basename "$f").new"
		rm -f "$t"
		cat >"$t"
		chmod "$2" "$t"
		mv -f "$t" "$f"
	}
	yaml_ok() { [[ $1 =~ ^[A-Za-z0-9._:/@+=-]+$ ]]; }
	ncompose() { docker compose -p "lucid-node-$role" -f "$P$ND/$role/compose.yaml" "$@"; }
	node_agent() {
		mkdir -p "$P$NODE_OPT"
		put "$NODE_OPT/$AGENT" 0755 <<'AGENT_EOF'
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
		put "/etc/systemd/system/$AGENT.service" 0644 <<EOF
[Unit]
Description=Lucid node agent (health reports to the relay)
After=network-online.target docker.service

[Service]
Type=oneshot
ExecStart=$NODE_OPT/$AGENT
EOF
		put "/etc/systemd/system/$AGENT.timer" 0644 <<EOF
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
	# node_join: as meet-linux.sh's (the code, the file or the attestation; the answer in $LUCID_TMP/answer.json, the
	# certificate and key in $NODE_ETC).
	node_join() {
		local code="" ca_text="" f_role f_region status why address url_re='^https://[][A-Za-z0-9.:-]+$'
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
		if [ -n "$attest" ]; then [[ $relay_url =~ $url_re ]] || die "$W_NODE_ATTEST"; else [[ $relay_url =~ $url_re ]] || die "$W_NODE_CODE"; fi
		[ -n "$region" ] || die "$W_NODE_REGION"
		mkdir -p "$P$NODE_ETC"
		chmod 0700 "$P$NODE_ETC"
		printf '%s\n' "$ca_text" | put "$NODE_ETC/ca.crt" 0644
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
		jq -r '.cert_pem + .chain_pem' "$LUCID_TMP/answer.json" | put "$NODE_ETC/node.crt" 0644
		jq -n --arg relay "$relay_url" --arg role "$role" --arg region "$region" --arg node "$(jq -r .node "$LUCID_TMP/answer.json")" \
			--arg service "$node_service" --arg control "$node_control" \
			'{relay: $relay, role: $role, region: $region, node: $node, service: $service, control: $control}' |
			put "$NODE_ETC/node.json" 0644
		say "Node $(jq -r .node "$LUCID_TMP/answer.json") joined region $region as a $role node; it serves once its first health report reaches the relay."
	}
	node_start() {
		node_agent
		ncompose up -d
		systemctl daemon-reload
		systemctl enable --now "$AGENT.timer"
	}
	node_media() {
		local key secret max addr pw master rtls d="$ND/media"
		local -a sentinels=()
		[ -n "$host" ] && [ -f "$tls_cert" ] && [ -f "$tls_key" ] || die "$W_NODE_TLS"
		node_service=lucid-node-livekit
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
		# the folder above stays owner-only; the mounted ones are readable by the containers' users
		mkdir -p "$P$d/tls"
		chmod 0755 "$P$d" "$P$d/tls"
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
			say "node_selector:"
			say "  kind: sysload"
			say "  sysload_limit: 0.9"
			say "  sort_by: rooms"
			say "turn:"
			say "  enabled: false"
			say "logging:"
			say "  level: info"
		} | put "$d/livekit.yaml" 0644
		put "$d/tls/sfu.crt" 0644 <"$tls_cert"
		put "$d/tls/sfu.key" 0644 <"$tls_key"
		put "$d/Caddyfile" 0644 <<EOF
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
		put "$d/compose.yaml" 0644 <<EOF
# Lucid media node (SC-1b). Written by the Lucid relay installer.
services:
  livekit:
    image: $LIVEKIT_IMAGE
    container_name: lucid-node-livekit
    network_mode: host
    init: true
    # a drained node exits 0 and stays stopped; a crash restarts it
    restart: on-failure
    stop_grace_period: 30s
    command: ["--config", "/etc/livekit.yaml"]
    volumes:
      - ./livekit.yaml:/etc/livekit.yaml:ro
  caddy:
    image: $CADDY_IMAGE
    container_name: lucid-node-caddy
    network_mode: host
    restart: unless-stopped
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
      - ./tls:/etc/caddy/lucid-sfu:ro
EOF
		node_start
		say "Done. Media node wss://$host:$sfu_port in region $region. Open TCP $sfu_port, TCP 7881 and UDP 50000 to 60000 to the people of this region; keep TCP 6789 (metrics) closed."
	}
	node_turn() {
		local secret r a d="$ND/turn"
		[ -n "$host" ] && [ -f "$tls_cert" ] && [ -f "$tls_key" ] || die "$W_NODE_TLS"
		node_service=lucid-node-coturn
		node_join
		secret=$(jq -r '.turn.secret // empty' "$LUCID_TMP/answer.json")
		yaml_ok "$secret" || die "The relay's answer does not read. Nothing was started."
		# the folder above stays owner-only; the mounted ones are readable by the containers' users
		mkdir -p "$P$d/tls"
		chmod 0755 "$P$d" "$P$d/tls"
		put "$d/tls/turn.crt" 0644 <"$tls_cert"
		put "$d/tls/turn.key" 0644 <"$tls_key"
		{
			say "# coturn of a Lucid TURN node (SC-1b). Written by the Lucid relay installer; run it again to change it."
			printf '%s\n' listening-port=3478 tls-listening-port=5349 min-port=49160 max-port=49260 fingerprint use-auth-secret \
				"static-auth-secret=$secret" "realm=$host" cert=/etc/coturn/lucid/turn.crt pkey=/etc/coturn/lucid/turn.key \
				no-tlsv1 no-tlsv1_1 no-cli no-multicast-peers no-loopback-peers no-rfc5780 no-stun-backward-compatibility \
				response-origin-only-with-rfc5780 total-quota=100 stale-nonce=600 log-file=stdout simple-log
			for r in 0.0.0.0-0.255.255.255 10.0.0.0-10.255.255.255 100.64.0.0-100.127.255.255 127.0.0.0-127.255.255.255 \
				169.254.0.0-169.254.255.255 172.16.0.0-172.31.255.255 192.0.0.0-192.0.0.255 192.168.0.0-192.168.255.255 \
				198.18.0.0-198.19.255.255 224.0.0.0-255.255.255.255 ::1 ::ffff:0.0.0.0-::ffff:255.255.255.255 \
				64:ff9b::-64:ff9b::ffff:ffff fc00::-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff fe80::-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff; do
				say "denied-peer-ip=$r"
			done
			# no firewall of ours here: the host's own addresses are denied peers too
			{ ip -o addr show 2>/dev/null || true; } | awk '$2 != "lo" { split($4, a, "/"); if (a[1] !~ /^127\./ && a[1] != "::1") print "denied-peer-ip=" a[1] }'
			if [ -n "$external" ]; then say "external-ip=$external"; fi
		} | put "$d/turnserver.conf" 0644
		put "$d/compose.yaml" 0644 <<EOF
# Lucid TURN node (SC-1b). Written by the Lucid relay installer.
services:
  coturn:
    image: $COTURN_IMAGE
    container_name: lucid-node-coturn
    network_mode: host
    init: true
    restart: unless-stopped
    command: ["-c", "/etc/coturn/turnserver.conf"]
    volumes:
      - ./turnserver.conf:/etc/coturn/turnserver.conf:ro
      - ./tls:/etc/coturn/lucid:ro
EOF
		node_start
		say "Done. TURN node $host in region $region. Open UDP and TCP 3478, TCP 5349 and UDP 49160 to 49260."
	}
	node_redis() {
		local pw name="lucid-$region" me d="$ND/redis"
		[ -f "$password_file" ] || die "$W_REDIS_PW"
		pw=$(tr -d ' \r\n' <"$password_file")
		[[ $pw =~ ^[A-Za-z0-9._+=/-]{16,}$ ]] || die "$W_REDIS_PW"
		[ -n "$external" ] || die "Pass --external-ip <this host's address on the region's network>."
		me=${external%%/*}
		if [ -n "$replica_of" ] && ! [[ $replica_of =~ ^[0-9A-Fa-f.:]+$ ]]; then die "$W_USAGE"; fi
		mkdir -p "$P$d/sentinel" "$P$d/data"
		chmod 0777 "$P$d/sentinel" "$P$d/data"
		put "$d/redis.conf" 0644 <<EOF
# Redis for region $region's LiveKit cluster (SC-1 P26). Written by the Lucid relay installer.
bind 127.0.0.1 $me
port 6379
dir /data
protected-mode yes
requirepass $pw
masterauth $pw
replica-announce-ip $me
$( [ -n "$replica_of" ] && printf 'replicaof %s 6379\n' "$replica_of")
EOF
		# Sentinel rewrites its own file; ours is written once, then left to it.
		if ! grep -q "^sentinel monitor $name " "$P$d/sentinel/sentinel.conf" 2>/dev/null; then
			put "$d/sentinel/sentinel.conf" 0666 <<EOF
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
		put "$d/compose.yaml" 0644 <<EOF
# Lucid Redis with Sentinel (SC-1 P26). Written by the Lucid relay installer.
services:
  redis:
    image: $REDIS_IMAGE
    container_name: lucid-node-redis
    network_mode: host
    restart: unless-stopped
    command: ["redis-server", "/usr/local/etc/redis/redis.conf"]
    volumes:
      - ./redis.conf:/usr/local/etc/redis/redis.conf:ro
      - ./data:/data
  sentinel:
    image: $REDIS_IMAGE
    container_name: lucid-node-sentinel
    network_mode: host
    restart: unless-stopped
    command: ["redis-server", "/etc/sentinel/sentinel.conf", "--sentinel"]
    volumes:
      - ./sentinel:/etc/sentinel
EOF
		ncompose up -d
		say "Done. Redis and Sentinel ($name) on $me for region $region. Open TCP 6379 and 26379 to this region's media nodes and the other Redis hosts only."
		say "Run this on three hosts (the first without --replica-of, the other two with --replica-of $me) and add to relay.json:"
		say "  \"media_pools\": {\"$region\": {\"sentinel_master\": \"$name\", \"sentinel_addresses\": [\"<host 1>:26379\", \"<host 2>:26379\", \"<host 3>:26379\"], \"password_file\": \"/etc/lucid-meet/redis-$region.pw\"}}"
	}
	if [ "$role" != relay ]; then
		if [ "$action" = uninstall ]; then
			if [ -f "$P$ND/$role/compose.yaml" ]; then ncompose down; fi
			systemctl disable --now "$AGENT.timer" 2>/dev/null || true
			rm -f "$P/etc/systemd/system/$AGENT.timer" "$P/etc/systemd/system/$AGENT.service" "$P$NODE_OPT/$AGENT"
			if [ "$purge" = 1 ]; then rm -rf "$P${ND:?}/${role:?}" "$P${NODE_ETC:?}" "$P${NODE_OPT:?}"; fi
			say "Removed the $role node's containers. Remove the node in the Admin Console too (Drain, then Remove), so its certificate is revoked."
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
		local t
		for t in jq openssl curl; do command -v "$t" >/dev/null 2>&1 || die "Install jq, openssl and curl on this host first."; done
		LUCID_TMP=$(mktemp -d)
		mkdir -p "$P$ND/$role"
		case "$role" in
		media | turn)
			[ -n "$join$attest" ] || die "$W_NODE_JOIN"
			if [ "$role" = media ]; then node_media; else node_turn; fi
			;;
		redis) node_redis ;;
		esac
		return 0
	fi

	local image compose_file="$P$D/compose.yaml"
	local -a vols=(-v "$VOL_ETC:$ETC" -v "$VOL_STATE:$STATE")
	# One-shot containers for every file inside a volume (M7).
	vput() { docker run --rm -i --user 10001 "${vols[@]}" "$1" sh -c 'umask 077; cat > "$1"' sh "$2"; }
	vcat() { docker run --rm --user 10001 "${vols[@]}" "$1" cat "$2"; }
	vhas() { docker run --rm --user 10001 "${vols[@]}" "$1" test -e "$2" >/dev/null 2>&1; }
	compose() { docker compose -p "$PROJECT" -f "$compose_file" "$@"; }
	local d_host="" d_turn="" d_clients="" d_pki=""
	read_env() {
		local k val
		[ -f "$1" ] || return 1
		while IFS='=' read -r k val; do
			safe "$val" || die "The relay program does not run on this host: deploy.env does not read"
			case "$k" in
			HOST) d_host=$val ;;
			TURN_HOST) d_turn=$val ;;
			CLIENTS) d_clients=$val ;;
			PKI) d_pki=$val ;;
			"") ;;
			*) die "The relay program does not run on this host: deploy.env does not read" ;;
			esac
		done <"$1"
	}

	# ================= uninstall (5.8) =================
	if [ "$action" = uninstall ]; then
		if [ -f "$P$D/compose.yaml" ]; then
			local rc=0
			if compose exec -T relay test -e "$STATE/fleet.json" >/dev/null 2>&1; then
				compose exec -T relay lucid-relay meet fleet leave --config "$ETC/relay.json" || rc=$?
				if [ "$rc" = 0 ]; then say "The relay left the Admin Console."; else say "The console was not reached; the relay removed its link here. Remove it in the Admin Console too."; fi
			fi
			compose down
		fi
		if [ "$purge" = 1 ]; then
			docker volume rm -f "$VOL_ETC" "$VOL_STATE" >/dev/null 2>&1 || true
			if [ -f "$P$D/image" ]; then docker image rm -f "$(cat "$P$D/image")" >/dev/null 2>&1 || true; fi
			rm -rf "$P$D"
			say "Removed the relay program and its services."
		else
			say "Removed the relay program and its services. Kept the volumes $VOL_ETC and $VOL_STATE; add --purge to delete them."
		fi
		return 0
	fi

	# ================= install =================
	if [ -z "$console" ] || [ "$hprofile" != standard ]; then die "Docker is not offered under the High profile."; fi
	if [ -n "$profile" ] && [ "$profile" != "$hprofile" ]; then die "This console serves Standard relays only. Install a High relay from your release media."; fi
	profile=standard
	[[ $DEBIAN_DIGEST =~ ^sha256:[0-9a-f]{64}$ ]] || die "The relay program does not run on this host: this installer has no pinned base image"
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
	if [ -n "$pki_dir" ]; then
		local f
		for f in ca.crt relay.crt relay.key; do
			[ -f "$pki_dir/$f" ] || die "The folder must hold ca.crt, relay.crt and a matching relay.key, and relay.crt must come from ca.crt."
		done
		local cpub kpub
		cpub=$(openssl x509 -in "$pki_dir/relay.crt" -noout -pubkey 2>/dev/null || true)
		kpub=$(openssl pkey -in "$pki_dir/relay.key" -pubout 2>/dev/null || true)
		if [ -z "$cpub" ] || [ "$cpub" != "$kpub" ] || ! openssl verify -CAfile "$pki_dir/ca.crt" "$pki_dir/relay.crt" >/dev/null 2>&1; then
			die "The folder must hold ca.crt, relay.crt and a matching relay.key, and relay.crt must come from ca.crt."
		fi
	fi
	if [ -n "$ca_file" ]; then
		local ctext
		ctext=$(openssl x509 -in "$ca_file" -noout -text 2>/dev/null || true)
		if ! grep -q 'CA:TRUE' <<<"$ctext" || ! grep -Eq 'prime256v1|P-256' <<<"$ctext" ||
			! openssl verify -CAfile "$ca_file" "$ca_file" >/dev/null 2>&1 || grep -q 'PRIVATE KEY' "$ca_file"; then
			die "The CA file must be a self-signed P-256 CA certificate (ca.crt), never its key."
		fi
	fi
	ca_id() { openssl x509 -in "$1" -noout -pubkey | openssl pkey -pubin -outform DER | sha256sum | awk '{ print "m_" substr($1, 1, 32) }'; }

	local verifier="$P/usr/local/libexec/lucid-relay-release.py" key="$P/etc/lucid-release/trusted.pem"
	local media="${LUCID_RELEASE_MEDIA:-$P/var/cache/lucid-release/meet}" pin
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
	image="lucid-relay-local:$pin"
	verify_image() {
		[[ $1 =~ ^lucid-relay-local:[0-9a-f]{64}$ ]] || die "Unmanaged image: validate a restore point first."
		python3 -I "$verifier" verify-image --key "$key" --pin "${1#*:}"
	}
	# An install from before signed releases runs lucid-relay-local:<version>. Adopt it once: it must be the
	# image this installer recorded, present on this host, and the image the relay container runs (when one
	# runs). It is kept, untouched, as the restore point; the new image replaces it only after a good start.
	adopt_image() {
		local id running
		[[ $1 =~ ^lucid-relay-local:[0-9][0-9A-Za-z.+~-]*$ ]] || die "Unmanaged image: validate a restore point first."
		id=$(docker image inspect --format '{{.Id}}' "$1" 2>/dev/null) && [ -n "$id" ] ||
			die "The recorded relay image $1 is not on this host. Validate a restore point first."
		running=$(docker compose -p "$PROJECT" ps -q relay 2>/dev/null | head -n 1) || running=""
		if [ -n "$running" ] && [ "$(docker inspect --format '{{.Image}}' "$running")" != "$id" ]; then
			die "The relay container does not run the recorded image $1. Validate a restore point first."
		fi
		say "Adopting the relay image installed before signed releases ($1). It stays on this host as the restore point."
	}
	# Reruns (5.7), with the image of the earlier run.
	local mode=full old_image=""
	if [ -f "$P$D/image" ]; then
		old_image=$(cat "$P$D/image")
		if [[ $old_image =~ ^lucid-relay-local:[0-9a-f]{64}$ ]]; then
			verify_image "$old_image"
		else
			adopt_image "$old_image"
		fi
	fi
	if [ -f "$P$D/deployed-by" ] && [ -n "$old_image" ] && vhas "$old_image" "$STATE/fleet.json"; then
		local url inst
		url=$({ vcat "$old_image" "$STATE/fleet.json" 2>/dev/null || true; } | { grep -o '"fleetUrl"[[:space:]]*:[[:space:]]*"[^"]*"' || true; } | awk -F'"' 'NR == 1 { print $4 }')
		if [ "$url" != "$console" ]; then
			say "This relay belongs to another Admin Console (${url:-unknown}). Nothing was changed."
			return 1
		fi
		inst=$({ docker run --rm "$old_image" lucid-relay --version 2>/dev/null || true; } | awk 'NR == 1 { print $NF }')
		if [ -n "$version" ] && [ -n "$inst" ] && [ "$inst" != "$version" ] &&
			[ "$(printf '%s\n%s\n' "$inst" "$version" | sort -V | awk 'NR == 1')" = "$version" ]; then
			say "This host runs version $inst, newer than $version. Nothing was changed."
			return 1
		fi
		mode=update
	fi

	LUCID_TMP=$(mktemp -d)
	mkdir -p "$P$D"
	chmod 0750 "$P$D"
	chown root:root "$P$D"
	if [ ! -f "$P$D/deployed-by" ] || [ "$(cat "$P$D/deployed-by")" != installed ]; then
		say installing >"$P$D/deployed-by"
	fi

	# ---- the program (5.2 step 4) ----
	local ctx="$LUCID_TMP/context" got new="$binary"
	if [ -z "$new" ]; then
		new="$LUCID_TMP/lucid-relay"
		curl -fsS --proto =https -k --pinnedpubkey "$pins" -o "$new" "$console/fleet/v1/install/lucid-relay?e=$enrollment"
	fi
	got=$(sha256sum "$new" | awk '{ print $1 }')
	if [ -n "$binary" ]; then say "Relay program SHA-256: $got. It must match your release notes."; fi
	if [ "$got" != "$sha" ]; then die "The downloaded relay program does not match SHA-256 $sha. Nothing was installed."; fi
	python3 -I "$verifier" image-context --key "$key" --profile standard --pin "$pin" --out "$ctx" --media "$media" --binary "$new"

	# ---- the wrappers (R3-L2, R4-L1) ----
	cat >"$ctx/lucid-relay-run" <<'EOF'
#!/bin/sh
# Runs the relay as a child and forwards TERM and INT to it. When the relay exits 78 (a configuration
# it refuses), it logs once and sleeps instead of exiting, so the container stays up without a restart
# loop; any other exit is passed through.
child=""
trap 'if [ -n "$child" ]; then kill -TERM "$child" 2>/dev/null; fi' TERM INT
"$@" &
child=$!
wait "$child"
rc=$?
while kill -0 "$child" 2>/dev/null; do
	wait "$child"
	rc=$?
done
if [ "$rc" -eq 78 ]; then
	echo "lucid-relay-run: the relay exited 78; see its words above. Waiting without a restart." >&2
	sleep infinity &
	child=$!
	wait "$child"
	exit 0
fi
exit "$rc"
EOF
	cat >"$ctx/lucid-turn" <<'EOF'
#!/bin/sh
# Runs coturn as a child, forwards TERM and INT to it, and restarts it when the relay certificate
# changes (checked every 60 s).
conf=/etc/lucid-meet/turnserver.conf
crt=/var/lib/lucid-meet/pki/current/relay.crt
child=""
pause=""
stop=0
trap 'stop=1; for p in $child $pause; do kill -TERM "$p" 2>/dev/null; done' TERM INT
sum() { sha256sum "$crt" 2>/dev/null | cut -d " " -f 1; }
while [ "$stop" = 0 ]; do
	last=$(sum)
	turnserver -c "$conf" &
	child=$!
	while [ "$stop" = 0 ] && kill -0 "$child" 2>/dev/null; do
		sleep 60 &
		pause=$!
		wait "$pause"
		pause=""
		if [ "$stop" = 0 ] && [ "$(sum)" != "$last" ]; then
			kill -TERM "$child" 2>/dev/null
			break
		fi
	done
	wait "$child"
	rc=$?
	child=""
	[ "$stop" = 0 ] || exit "$rc"
	sleep 1
done
EOF
	chmod 0755 "$ctx/lucid-relay-run" "$ctx/lucid-turn"
	cat >"$ctx/Dockerfile" <<EOF
FROM debian:13-slim@$DEBIAN_DIGEST
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates coturn && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 --user-group --no-create-home --home-dir /nonexistent --shell /usr/sbin/nologin lucid && mkdir -p $ETC $STATE && chown 10001:10001 $ETC $STATE
COPY $pin/ /opt/lucid-meet/
RUN ln -s /opt/lucid-meet/lucid-relay /usr/local/bin/lucid-relay
COPY lucid-relay-run /usr/local/bin/lucid-relay-run
COPY lucid-turn /usr/local/bin/lucid-turn
USER 10001
EOF
	if [ "$image" != "$old_image" ]; then
		docker build -t "$image" "$ctx"
		verify_image "$image"
	fi

	# ---- volumes, given to uid 10001 once ----
	local vol
	for vol in "$VOL_ETC" "$VOL_STATE"; do
		if ! docker volume inspect "$vol" >/dev/null 2>&1; then
			docker volume create "$vol" >/dev/null
			docker run --rm --user 0 -v "$vol:/v" "$image" chown -R 10001:10001 /v
		fi
	done

	# ---- TURN secret (kept on every rerun) ----
	if ! vhas "$image" "$ETC/turn.secret"; then
		od -An -N32 -tx1 /dev/urandom | tr -d ' \n' | vput "$image" "$ETC/turn.secret"
	fi

	# ---- own certificate or the organization CA ----
	if [ -n "$pki_dir" ]; then
		docker run --rm --user 10001 "${vols[@]}" "$image" mkdir -p "$STATE/pki/placed"
		vput "$image" "$STATE/pki/ca.crt" <"$pki_dir/ca.crt"
		vput "$image" "$STATE/pki/placed/relay.crt" <"$pki_dir/relay.crt"
		vput "$image" "$STATE/pki/placed/relay.key" <"$pki_dir/relay.key"
		if [ -f "$pki_dir/crl.pem" ]; then vput "$image" "$STATE/pki/crl-root.pem" <"$pki_dir/crl.pem"; fi
		docker run --rm --user 10001 "${vols[@]}" "$image" sh -c 'ln -sfn placed "$1/pki/current.new" && mv -Tf "$1/pki/current.new" "$1/pki/current"' sh "$STATE"
		say "Organization CA on this host: $(ca_id "$pki_dir/ca.crt")."
	elif [ -n "$ca_file" ]; then
		docker run --rm --user 10001 "${vols[@]}" "$image" mkdir -p "$STATE/pki"
		vput "$image" "$STATE/pki/ca.crt" <"$ca_file"
		say "Organization CA on this host: $(ca_id "$ca_file")."
	fi

	# ---- enroll ----
	if [ "$mode" = full ]; then
		compose down >/dev/null 2>&1 || true
		docker run --rm --user 10001 "${vols[@]}" "$image" rm -f "$STATE/fleet-pending.json" "$ETC/deploy.env"
		local run_image="$image"
		# The installer marker (R2-M1): only in a one-shot enroll image, only with no --binary.
		if [ -n "$enrollment" ] && [ -z "$binary" ]; then
			local ectx="$LUCID_TMP/enroll"
			mkdir -p "$ectx"
			printf '{"enrollment": "%s", "sha256": "%s", "at": %s}\n' "$enrollment" "$sha" "$(date +%s)" >"$ectx/lucid-deploy"
			cat >"$ectx/Dockerfile" <<EOF
FROM $image
USER 0
COPY lucid-deploy /usr/local/lib/lucid-deploy
RUN chown 0:0 /usr/local/lib/lucid-deploy && chmod 0444 /usr/local/lib/lucid-deploy
USER 10001
EOF
			run_image="$image-enroll"
			LUCID_RM_IMAGE="$run_image"
			docker build -t "$run_image" "$ectx"
		fi
		local -a eargs=(lucid-relay meet enroll "$console" --config "$ETC/relay.json" --deploy docker --profile standard)
		if [ -n "$pki_dir" ]; then eargs+=(--pki own); else eargs+=(--pki console); fi
		[ -n "$admins" ] && eargs+=(--admins "$admins")
		[ -n "$host" ] && eargs+=(--host "$host")
		[ -n "$turn_host" ] && eargs+=(--turn-host "$turn_host")
		eargs+=(--deploy-env-out "$ETC/deploy.env")
		local -a cmount=()
		if [ -n "$code_file" ]; then
			local cdir="$LUCID_TMP/code"
			mkdir -p "$cdir"
			cp "$code_file" "$cdir/code"
			chmod 0700 "$cdir"; chmod 0600 "$cdir/code"
			chown 10001:10001 "$cdir" "$cdir/code"
			cmount=(-v "$cdir:/run/code")
			eargs+=(--code-file /run/code/code)
		fi
		local erc=0
		if tty_ok; then
			docker run --rm -it --user 10001 "${vols[@]}" "${cmount[@]}" "$run_image" "${eargs[@]}" </dev/tty >/dev/tty 2>&1 || erc=$?
		else
			docker run --rm -i --user 10001 "${vols[@]}" "${cmount[@]}" "$run_image" "${eargs[@]}" </dev/null || erc=$?
		fi
		if [ -n "$code_file" ]; then rm -f "$code_file"; fi
		if [ "$run_image" != "$image" ]; then
			docker image rm -f "$run_image" >/dev/null 2>&1 || true
			LUCID_RM_IMAGE=""
		fi
		[ "$erc" = 0 ] || exit 1
	fi
	{ vcat "$image" "$ETC/deploy.env" 2>/dev/null || true; } >"$LUCID_TMP/deploy.env"
	read_env "$LUCID_TMP/deploy.env" || true
	[ -n "$d_host" ] || d_host=$host
	[ -n "$d_turn" ] || d_turn=${turn_host:-$d_host}

	# ---- coturn: no host firewall of ours here, so the host's own addresses are denied peers ----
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
cert=$STATE/pki/current/relay.crt
pkey=$STATE/pki/current/relay.key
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
			say "denied-peer-ip=$a"
		done < <(host_addrs)
		if [ -n "$external" ]; then say "external-ip=$external"; fi
		cat <<'EOF'
# Logs go to the container's output (docker compose logs turn). No verbose: that logs every request.
log-file=stdout
simple-log
pidfile=/tmp/turnserver.pid
EOF
	}
	local secret
	secret=$(vcat "$image" "$ETC/turn.secret")
	turn_conf "$secret" "$d_host" | vput "$image" "$ETC/turnserver.conf"
	say "This installer did not write a firewall here, so TURN may not relay to this host's own addresses. Calls between two people who both need TURN fail until you open UDP 49160 to 49260 toward $(host_addrs | paste -sd, - | sed 's/,/, /g') in your firewall and run again with --allow-peer for those addresses."

	# ---- compose.yaml ----
	compose_file="$P$D/compose.candidate.yaml"
	cat >"$compose_file" <<EOF
name: $PROJECT
services:
  relay:
    image: $image
    entrypoint: ["/usr/local/bin/lucid-relay-run"]
    command: ["lucid-relay", "meet", "--config", "$ETC/relay.json"]
    stop_grace_period: 30s
    init: true
    restart: unless-stopped
    read_only: true
    tmpfs:
      - /tmp
    ports:
      - "443:443"
    sysctls:
      net.ipv4.ip_unprivileged_port_start: 0
    volumes:
      - $VOL_ETC:$ETC
      - $VOL_STATE:$STATE
  turn:
    image: $image
    entrypoint: ["/usr/local/bin/lucid-turn"]
    init: true
    restart: unless-stopped
    read_only: true
    tmpfs:
      - /tmp
    network_mode: host
    volumes:
      - $VOL_ETC:$ETC:ro
      - $VOL_STATE:$STATE:ro
volumes:
  $VOL_ETC:
    external: true
  $VOL_STATE:
    external: true
EOF

	# ---- start and wait ----
	LUCID_STOP=(docker compose -p "$PROJECT" -f "$compose_file" stop)
	compose up -d
	say "Starting the relay and joining the console..."
	local _n out
	for _n in $(seq 1 60); do
		if out=$(compose exec -T relay lucid-relay meet fleet status --config "$ETC/relay.json" --fingerprint 2>/dev/null) && [ -n "$out" ]; then
			say "Relay fingerprint: $out"
			say "In the Admin Console, check that it shows the same fingerprint, then press Confirm relay."
			verify_image "$image"
			say "$image" >"$P$D/image.new"
			mv -f "$compose_file" "$P$D/compose.yaml"
			LUCID_STOP=(docker compose -p "$PROJECT" -f "$P$D/compose.yaml" stop)
			mv -f "$P$D/image.new" "$P$D/image"
			say installed >"$P$D/deployed-by"
			LUCID_STOP=()
			if [ "$mode" = update ]; then
				say "This relay already belongs to this Admin Console. Updated the program to $version and restarted it."
			else
				say "Done. Relay https://$d_host on TCP 443; TURN $d_turn on UDP and TCP 3478, TCP 5349 and UDP 49160 to 49260."
			fi
			return 0
		fi
		sleep 2
	done
	say "The relay did not join within 2 minutes. Last log lines:"
	compose logs --tail 30 relay 2>/dev/null || true
	return 1
}
{ main "$@"; exit $?; }
