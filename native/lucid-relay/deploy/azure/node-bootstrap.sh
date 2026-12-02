#!/bin/bash
# Lucid Meeting Hub node bootstrap on an Azure scale set instance (contract SC-1d). main.bicep places this file and
# /etc/lucid-bootstrap/{env.json,ca.crt} through cloud-init, which runs it once per instance. It
#   1. reads the instance's private and public IPv4 addresses from the Instance Metadata Service (IMDS), or the
#      public one from Azure Resource Manager with the scale set's managed identity when IMDS does not list it;
#   2. names the node ip-<a>-<b>-<c>-<d>.<node_domain> (one DNS A record per address of the scale set's public IP
#      prefix, made once by the operator);
#   3. fetches the TLS certificate for that name from Key Vault with the scale set's managed identity and checks
#      that it covers the name;
#   4. downloads the pinned meet-linux.sh, checks its SHA-256 and runs it with --attest azure (the automatic join).
# Nothing here is a secret; the TLS key only ever lives under /run until meet-linux.sh installs it.
set -euo pipefail
umask 077

conf=/etc/lucid-bootstrap/env.json
work=/run/lucid-bootstrap
rm -rf "$work"
mkdir -p "$work"
trap 'rm -rf "$work"' EXIT

say() { printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$*"; }
die() { say "$1"; exit 1; }
val() { jq -er --arg k "$1" '.[$k]' "$conf"; }
# retry <command...>: up to 40 tries 15 s apart (10 min). The scale set's role assignments are made right after the
# scale set itself, so the first instances can boot before they apply.
retry() {
	local n
	for n in $(seq 1 40); do
		if "$@"; then return 0; fi
		say "Not yet ($1, try $n of 40); trying again in 15 s." >&2
		sleep 15
	done
	return 1
}
imds() { curl -sS --fail --noproxy '*' --max-time 10 -H 'Metadata: true' "http://169.254.169.254/metadata/$1"; }
# token <resource>: an access token of the scale set's system-assigned identity.
token() { imds "identity/oauth2/token?api-version=2018-02-01&resource=$1" | jq -er .access_token; }

role=$(val role)
region=$(val region)
relay=$(val relay)
script_url=$(val script_url)
script_sha=$(val script_sha256)
domain=$(val node_domain)
vault=$(val vault_uri)
cert_name=$(val cert_name)
arm=$(val arm)
vault_resource=$(val vault_resource)
ipv4_re='^[0-9]{1,3}(\.[0-9]{1,3}){3}$'

# ---- 1. addresses ----
retry imds 'instance?api-version=2021-02-01' >"$work/instance.json" || die "The Instance Metadata Service did not answer. Nothing was installed."
private=$(jq -r '.network.interface[0].ipv4.ipAddress[0].privateIpAddress // empty' "$work/instance.json")
public=$(jq -r '.network.interface[0].ipv4.ipAddress[0].publicIpAddress // empty' "$work/instance.json")
[[ $private =~ $ipv4_re ]] || die "The Instance Metadata Service lists no private IPv4 address. Nothing was installed."
if ! [[ $public =~ $ipv4_re ]]; then
	sub=$(jq -r '.compute.subscriptionId' "$work/instance.json")
	rg=$(jq -r '.compute.resourceGroupName' "$work/instance.json")
	ss=$(jq -r '.compute.vmScaleSetName' "$work/instance.json")
	vm=$(jq -r '.compute.name' "$work/instance.json")
	instance=${vm##*_}
	[[ $instance =~ ^[0-9]+$ ]] || die "This instance ($vm) is not one of a Uniform scale set. Nothing was installed."
	public_from_arm() {
		local t
		t=$(token "$arm") || return 1
		curl -sS --fail --proto =https --max-time 30 -H "Authorization: Bearer $t" \
			"${arm}subscriptions/$sub/resourceGroups/$rg/providers/Microsoft.Compute/virtualMachineScaleSets/$ss/publicIPAddresses?api-version=2024-05-01" >"$work/pips.json" || return 1
		public=$(jq -r --arg m "/virtualmachines/$instance/" \
			'[.value[] | select((.properties.ipConfiguration.id // "" | ascii_downcase) | contains($m)) | .properties.ipAddress // empty][0] // empty' "$work/pips.json")
		[[ $public =~ $ipv4_re ]]
	}
	retry public_from_arm || die "No public IPv4 address for instance $instance of $ss (IMDS and Azure Resource Manager). Nothing was installed."
fi
host="ip-${public//./-}.$domain"
say "Instance addresses: public $public, private $private; node name $host."

# ---- 2. the TLS certificate for the node name ----
fetch_cert() {
	local t
	t=$(token "$vault_resource") || return 1
	curl -sS --fail --proto =https --max-time 30 -H "Authorization: Bearer $t" "${vault}secrets/$cert_name?api-version=7.4" >"$work/secret.json"
}
retry fetch_cert || die "Key Vault did not hand out the certificate $cert_name to this scale set's identity. Nothing was installed."
case "$(jq -r '.contentType // empty' "$work/secret.json")" in
application/x-pkcs12)
	jq -r .value "$work/secret.json" | base64 -d >"$work/tls.pfx"
	pk12() { openssl pkcs12 -in "$work/tls.pfx" -passin pass: "$@" 2>/dev/null || openssl pkcs12 -legacy -in "$work/tls.pfx" -passin pass: "$@"; }
	pk12 -nocerts -nodes -out "$work/bundle.key"
	{ pk12 -clcerts -nokeys; pk12 -cacerts -nokeys; } >"$work/bundle.pem"
	;;
application/x-pem-file)
	jq -r .value "$work/secret.json" >"$work/bundle.pem"
	cp "$work/bundle.pem" "$work/bundle.key"
	;;
*) die "The Key Vault certificate $cert_name is neither PKCS #12 nor PEM. Nothing was installed." ;;
esac
rm -f "$work/secret.json" "$work/tls.pfx"
openssl pkey -in "$work/bundle.key" -out "$work/tls.key" || die "The Key Vault certificate $cert_name holds no private key. Nothing was installed."
sed -n '/-----BEGIN CERTIFICATE-----/,/-----END CERTIFICATE-----/p' "$work/bundle.pem" >"$work/tls.crt"
rm -f "$work/bundle.key" "$work/bundle.pem"
openssl x509 -in "$work/tls.crt" -noout -checkhost "$host" | grep -q 'does match certificate' ||
	die "The Key Vault certificate $cert_name does not cover $host: it must hold *.$domain. Nothing was installed."
openssl x509 -in "$work/tls.crt" -noout -checkend 86400 >/dev/null || die "The Key Vault certificate $cert_name expires within a day. Nothing was installed."

# ---- 3. the pinned installer ----
retry curl -fsSL --proto =https --max-time 120 -o "$work/meet-linux.sh" "$script_url" || die "meet-linux.sh could not be downloaded from $script_url. Nothing was installed."
got=$(sha256sum "$work/meet-linux.sh" | awk '{ print $1 }')
[ "$got" = "$script_sha" ] || die "meet-linux.sh from $script_url has SHA-256 $got, not the pinned $script_sha. Nothing was installed."

# ---- 4. install and join ----
say "Running meet-linux.sh --role $role --region $region --attest azure."
bash "$work/meet-linux.sh" --role "$role" --region "$region" --attest azure --relay "$relay" --ca /etc/lucid-bootstrap/ca.crt \
	--host "$host" --external-ip "$public/$private" --tls-cert "$work/tls.crt" --tls-key "$work/tls.key"
say "Done."
