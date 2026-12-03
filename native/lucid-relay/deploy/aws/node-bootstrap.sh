#!/bin/bash
# Lucid Meeting Hub node bootstrap on an EC2 instance of an Auto Scaling group (contract SC-1f). The launch template's
# cloud-init places this file and /etc/lucid-bootstrap/{env.json,ca.crt} and runs it once per instance. It
#   1. reads the instance's id, AWS region and private IPv4 address from IMDSv2, and its instance profile's
#      temporary credentials;
#   2. takes a free Elastic IP of its pool (tag lucid-pool) and names the node ip-<a>-<b>-<c>-<d>.<node_domain> (one
#      DNS A record per pool address, made once by the operator or by Terraform with route53_zone_id);
#   3. fetches the TLS certificate and key for that name from Secrets Manager and checks that it covers the name;
#   4. downloads the pinned meet-linux.sh, checks its SHA-256 and runs it with --attest aws (the automatic join).
# Every AWS call is signed here with Signature Version 4 (openssl); there is no AWS CLI and no stored key. The TLS key
# only ever lives under /run until meet-linux.sh installs it.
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
# retry <command...>: up to 40 tries 15 s apart (10 min). The role's policy is attached right after the group itself,
# so the first instances can boot before it applies; two instances may also race for the same address.
retry() {
	local n
	for n in $(seq 1 40); do
		if "$@"; then return 0; fi
		say "Not yet ($1, try $n of 40); trying again in 15 s." >&2
		sleep 15
	done
	return 1
}

role=$(val role)
region=$(val region)
pool=$(val pool)
relay=$(val relay)
script_url=$(val script_url)
script_sha=$(val script_sha256)
domain=$(val node_domain)
secret_arn=$(val tls_secret_arn)
ipv4_re='^[0-9]{1,3}(\.[0-9]{1,3}){3}$'
form='application/x-www-form-urlencoded; charset=utf-8'

# ---- IMDSv2 and the instance profile's credentials ----
imds_token=""
imds() { curl -sS --fail --noproxy '*' --max-time 10 -H "X-aws-ec2-metadata-token: $imds_token" "http://169.254.169.254/latest/$1"; }
session_token() {
	imds_token=$(curl -sS --fail --noproxy '*' --max-time 10 -X PUT -H 'X-aws-ec2-metadata-token-ttl-seconds: 21600' http://169.254.169.254/latest/api/token)
}
key_id="" secret="" session=""
credentials() {
	local name
	name=$(imds meta-data/iam/security-credentials/ | head -n 1 | tr -d ' \r\n') || return 1
	[[ $name =~ ^[A-Za-z0-9+=,.@_-]{1,64}$ ]] || return 1
	imds "meta-data/iam/security-credentials/$name" >"$work/credentials.json" || return 1
	key_id=$(jq -er .AccessKeyId "$work/credentials.json") || return 1
	secret=$(jq -er .SecretAccessKey "$work/credentials.json") || return 1
	session=$(jq -er .Token "$work/credentials.json") || return 1
	rm -f "$work/credentials.json"
}

hmac256() { printf '%s' "$2" | openssl dgst -sha256 -mac HMAC -macopt "$1" | awk '{ print $NF }'; }
sha256() { printf '%s' "$1" | sha256sum | awk '{ print $1 }'; }

# aws_post <service> <content type> <X-Amz-Target or ""> <body>: one signed POST to <service>.<region>.amazonaws.com;
# the answer in $work/answer, the HTTP status on stdout.
aws_post() {
	local service=$1 type=$2 target=$3 body=$4 host amz_date day headers signed canonical scope to_sign k sig status
	host="$service.$aws_region.amazonaws.com"
	amz_date=$(date -u +%Y%m%dT%H%M%SZ)
	day=${amz_date:0:8}
	headers=$(printf 'content-type:%s\nhost:%s\nx-amz-date:%s\nx-amz-security-token:%s' "$type" "$host" "$amz_date" "$session")
	signed="content-type;host;x-amz-date;x-amz-security-token"
	if [ -n "$target" ]; then
		headers=$(printf '%s\nx-amz-target:%s' "$headers" "$target")
		signed="$signed;x-amz-target"
	fi
	canonical=$(printf 'POST\n/\n\n%s\n\n%s\n%s' "$headers" "$signed" "$(sha256 "$body")")
	scope="$day/$aws_region/$service/aws4_request"
	to_sign=$(printf 'AWS4-HMAC-SHA256\n%s\n%s\n%s' "$amz_date" "$scope" "$(sha256 "$canonical")")
	k=$(hmac256 "key:AWS4$secret" "$day")
	k=$(hmac256 "hexkey:$k" "$aws_region")
	k=$(hmac256 "hexkey:$k" "$service")
	k=$(hmac256 "hexkey:$k" aws4_request)
	sig=$(hmac256 "hexkey:$k" "$to_sign")
	local -a h=(-H "Content-Type: $type" -H "X-Amz-Date: $amz_date" -H "X-Amz-Security-Token: $session"
		-H "Authorization: AWS4-HMAC-SHA256 Credential=$key_id/$scope, SignedHeaders=$signed, Signature=$sig")
	if [ -n "$target" ]; then h+=(-H "X-Amz-Target: $target"); fi
	status=$(curl -sS --proto =https --max-time 30 "${h[@]}" --data-binary "$body" -o "$work/answer" -w '%{http_code}' "https://$host/") || status=000
	printf '%s' "$status"
}

# xml_pairs <tag> <tag>: the two tags' texts of each item of $work/answer, one line each (order within an item free).
xml_pairs() {
	tr -d '\r\n' <"$work/answer" | grep -oE "<($1|$2)>[^<]*<" | awk -F'[<>]' -v a="$1" '
		{ if ($2 == a) x = $3; else y = $3; if (x != "" && y != "") { print x, y; x = ""; y = "" } }'
}

retry session_token || die "The EC2 Instance Metadata Service (IMDSv2) did not answer. Nothing was installed."
retry credentials || die "This instance has no credentials of its instance profile. Nothing was installed."
instance=$(imds meta-data/instance-id)
aws_region=$(imds meta-data/placement/region)
private=$(imds meta-data/local-ipv4)
[[ $instance =~ ^i-[0-9a-f]{8,17}$ ]] || die "IMDS gave no instance id. Nothing was installed."
[[ $private =~ $ipv4_re ]] || die "IMDS lists no private IPv4 address. Nothing was installed."

# ---- 1. a public address of the pool ----
public=""
take_address() {
	local status ip alloc
	credentials || return 1
	# one this instance already holds (a second run)
	status=$(aws_post ec2 "$form" "" "Action=DescribeAddresses&Version=2016-11-15&Filter.1.Name=instance-id&Filter.1.Value.1=$instance")
	[ "$status" = 200 ] || return 1
	ip=$(xml_pairs publicIp allocationId | awk 'NR == 1 { print $1 }')
	if [[ $ip =~ $ipv4_re ]]; then
		public=$ip
		return 0
	fi
	status=$(aws_post ec2 "$form" "" "Action=DescribeAddresses&Version=2016-11-15&Filter.1.Name=tag%3Alucid-pool&Filter.1.Value.1=$pool")
	[ "$status" = 200 ] || return 1
	while read -r ip alloc; do
		[[ $ip =~ $ipv4_re && $alloc =~ ^eipalloc-[0-9a-f]+$ ]] || continue
		# AllowReassociation=false: an address another instance holds is refused, the next one is tried
		status=$(aws_post ec2 "$form" "" "Action=AssociateAddress&Version=2016-11-15&AllocationId=$alloc&InstanceId=$instance&AllowReassociation=false")
		if [ "$status" = 200 ]; then
			public=$ip
			return 0
		fi
	done < <(xml_pairs publicIp allocationId | shuf)
	return 1
}
retry take_address || die "No free Elastic IP in pool $pool (all taken, or the node role may not associate them). Nothing was installed."
host="ip-${public//./-}.$domain"
say "Instance $instance addresses: public $public, private $private; node name $host."

# ---- 2. the TLS certificate for the node name ----
fetch_cert() {
	local status
	credentials || return 1
	status=$(aws_post secretsmanager "application/x-amz-json-1.1" secretsmanager.GetSecretValue "$(jq -cn --arg id "$secret_arn" '{SecretId: $id}')")
	[ "$status" = 200 ] || return 1
	jq -er .SecretString "$work/answer" >"$work/bundle.pem"
}
retry fetch_cert || die "Secrets Manager did not hand out $secret_arn to the node role. Nothing was installed."
rm -f "$work/answer"
openssl pkey -in "$work/bundle.pem" -out "$work/tls.key" || die "The secret $secret_arn holds no private key. Nothing was installed."
sed -n '/-----BEGIN CERTIFICATE-----/,/-----END CERTIFICATE-----/p' "$work/bundle.pem" >"$work/tls.crt"
rm -f "$work/bundle.pem"
openssl x509 -in "$work/tls.crt" -noout -checkhost "$host" | grep -q 'does match certificate' ||
	die "The certificate in $secret_arn does not cover $host: it must hold *.$domain. Nothing was installed."
openssl x509 -in "$work/tls.crt" -noout -checkend 86400 >/dev/null || die "The certificate in $secret_arn expires within a day. Nothing was installed."

# ---- 3. the pinned installer ----
retry curl -fsSL --proto =https --max-time 120 -o "$work/meet-linux.sh" "$script_url" || die "meet-linux.sh could not be downloaded from $script_url. Nothing was installed."
got=$(sha256sum "$work/meet-linux.sh" | awk '{ print $1 }')
[ "$got" = "$script_sha" ] || die "meet-linux.sh from $script_url has SHA-256 $got, not the pinned $script_sha. Nothing was installed."

# ---- 4. install and join ----
say "Running meet-linux.sh --role $role --region $region --attest aws."
bash "$work/meet-linux.sh" --role "$role" --region "$region" --attest aws --relay "$relay" --ca /etc/lucid-bootstrap/ca.crt \
	--host "$host" --external-ip "$public/$private" --tls-cert "$work/tls.crt" --tls-key "$work/tls.key"
say "Done."
