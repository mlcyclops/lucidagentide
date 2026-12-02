#!/bin/bash
# Lucid Meeting Hub node bootstrap on a Compute Engine instance of a regional managed instance group (contract SC-1f).
# The instance template's cloud-init places this file and /etc/lucid-bootstrap/{env.json,ca.crt} and runs it once per
# instance. It
#   1. reads the instance's project, zone, name and private IPv4 address from the metadata server;
#   2. takes a free reserved address of its pool (label lucid-pool) as its external address and names the node
#      ip-<a>-<b>-<c>-<d>.<node_domain> (one DNS A record per pool address, made once by the operator or by Terraform
#      with dns_managed_zone);
#   3. fetches the TLS certificate and key for that name from Secret Manager and checks that it covers the name; a
#      media node also trusts the region's Memorystore server CA (LiveKit speaks TLS to it);
#   4. downloads the pinned meet-linux.sh, checks its SHA-256 and runs it with --attest gcp (the automatic join).
# Every Google call uses the instance's service account token from the metadata server; no key file. The TLS key only
# ever lives under /run until meet-linux.sh installs it.
set -euo pipefail
umask 077

conf=/etc/lucid-bootstrap/env.json
work=/run/lucid-bootstrap
rm -rf "$work"
mkdir -p "$work"
trap 'rm -rf "$work"' EXIT

say() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*"; }
die() {
	say "$1"
	exit 1
}
val() { jq -er --arg k "$1" '.[$k]' "$conf"; }
# retry <command...>: up to 40 tries 15 s apart (10 min). The role bindings are made right after the group itself,
# so the first instances can boot before they apply; two instances may also race for the same address.
retry() {
	local n
	for n in $(seq 1 40); do
		if "$@"; then return 0; fi
		say "Not yet ($1, try $n of 40); trying again in 15 s." >&2
		sleep 15
	done
	return 1
}
metadata() { curl -sS --fail --noproxy '*' --max-time 10 -H 'Metadata-Flavor: Google' "http://metadata.google.internal/computeMetadata/v1/$1"; }
token() { metadata instance/service-accounts/default/token | jq -er .access_token; }
# google <method> <url> [json body]: one call with the service account's token; the answer in $work/answer, the HTTP
# status on stdout.
google() {
	local t status
	t=$(token) || {
		printf 000
		return 0
	}
	local -a body=()
	if [ $# -ge 3 ]; then body=(-H 'Content-Type: application/json' --data-binary "$3"); fi
	status=$(curl -sS --proto =https --max-time 30 -X "$1" -H "Authorization: Bearer $t" "${body[@]}" -o "$work/answer" -w '%{http_code}' "$2") || status=000
	printf '%s' "$status"
}

role=$(val role)
region=$(val region)
pool=$(val pool)
relay=$(val relay)
script_url=$(val script_url)
script_sha=$(val script_sha256)
domain=$(val node_domain)
secret=$(val tls_secret)
ipv4_re='^[0-9]{1,3}(\.[0-9]{1,3}){3}$'
compute=https://compute.googleapis.com/compute/v1

retry metadata project/project-id >"$work/project" || die "The metadata server did not answer. Nothing was installed."
project=$(cat "$work/project")
zone=$(metadata instance/zone | awk -F/ '{ print $NF }')
name=$(metadata instance/name)
private=$(metadata instance/network-interfaces/0/ip)
gcp_region=${zone%-*}
[[ $private =~ $ipv4_re ]] || die "The metadata server lists no private IPv4 address. Nothing was installed."

# ---- 1. a public address of the pool ----
public=$(metadata instance/network-interfaces/0/access-configs/0/external-ip 2>/dev/null || true)
# wait_op: the zone operation in $work/answer done, without an error
wait_op() {
	local link n
	link=$(jq -er .selfLink "$work/answer") || return 1
	for n in $(seq 1 30); do
		[ "$(jq -r .status "$work/answer")" = DONE ] && break
		sleep 2
		[ "$(google GET "$link")" = 200 ] || return 1
	done
	[ "$(jq -r .status "$work/answer")" = DONE ] && [ "$(jq -r '.error // empty' "$work/answer")" = "" ]
}
take_address() {
	local filter status ip
	filter=$(jq -rn --arg p "$pool" '"labels.lucid-pool=\"\($p)\" AND status=\"RESERVED\"" | @uri')
	status=$(google GET "$compute/projects/$project/regions/$gcp_region/addresses?filter=$filter")
	[ "$status" = 200 ] || return 1
	jq -r '.items[]?.address // empty' "$work/answer" | shuf >"$work/free"
	while read -r ip; do
		[[ $ip =~ $ipv4_re ]] || continue
		status=$(google POST "$compute/projects/$project/zones/$zone/instances/$name/addAccessConfig?networkInterface=nic0" \
			"$(jq -cn --arg ip "$ip" '{name: "External NAT", type: "ONE_TO_ONE_NAT", natIP: $ip, networkTier: "PREMIUM"}')")
		if [ "$status" = 200 ] && wait_op; then
			public=$ip
			return 0
		fi
	done <"$work/free"
	return 1
}
if ! [[ $public =~ $ipv4_re ]]; then
	retry take_address || die "No free reserved address in pool $pool (all taken, or the node service account may not use them). Nothing was installed."
fi
host="ip-${public//./-}.$domain"
say "Instance $name addresses: public $public, private $private; node name $host."

# ---- 2. the TLS certificate for the node name (and the Redis CA) ----
fetch_cert() {
	[ "$(google GET "https://secretmanager.googleapis.com/v1/projects/$project/secrets/$secret/versions/latest:access")" = 200 ] || return 1
	jq -er .payload.data "$work/answer" | base64 -d >"$work/bundle.pem"
}
retry fetch_cert || die "Secret Manager did not hand out the secret $secret to this node's service account. Nothing was installed."
rm -f "$work/answer"
openssl pkey -in "$work/bundle.pem" -out "$work/tls.key" || die "The secret $secret holds no private key. Nothing was installed."
sed -n '/-----BEGIN CERTIFICATE-----/,/-----END CERTIFICATE-----/p' "$work/bundle.pem" >"$work/tls.crt"
rm -f "$work/bundle.pem"
openssl x509 -in "$work/tls.crt" -noout -checkhost "$host" | grep -q 'does match certificate' ||
	die "The certificate in $secret does not cover $host: it must hold *.$domain. Nothing was installed."
openssl x509 -in "$work/tls.crt" -noout -checkend 86400 >/dev/null || die "The certificate in $secret expires within a day. Nothing was installed."
if [ "$role" = media ]; then
	jq -er .redis_ca_pem "$conf" >/usr/local/share/ca-certificates/lucid-memorystore.crt || die "The bootstrap settings carry no Memorystore server CA. Nothing was installed."
	chmod 0644 /usr/local/share/ca-certificates/lucid-memorystore.crt
	update-ca-certificates >/dev/null
fi

# ---- 3. the pinned installer ----
retry curl -fsSL --proto =https --max-time 120 -o "$work/meet-linux.sh" "$script_url" || die "meet-linux.sh could not be downloaded from $script_url. Nothing was installed."
got=$(sha256sum "$work/meet-linux.sh" | awk '{ print $1 }')
[ "$got" = "$script_sha" ] || die "meet-linux.sh from $script_url has SHA-256 $got, not the pinned $script_sha. Nothing was installed."

# ---- 4. install and join ----
say "Running meet-linux.sh --role $role --region $region --attest gcp."
bash "$work/meet-linux.sh" --role "$role" --region "$region" --attest gcp --relay "$relay" --ca /etc/lucid-bootstrap/ca.crt \
	--host "$host" --external-ip "$public/$private" --tls-cert "$work/tls.crt" --tls-key "$work/tls.key"
say "Done."
