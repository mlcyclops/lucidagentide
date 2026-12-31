#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# usage: fedora_root.sh <new folder>
#
# Unpacks the root folder of Fedora's container image there, for a machine that can run no container: the rpm test runs
# in it under proot. Needs curl, jq and tar.
set -eu
root=$1
api=https://registry.fedoraproject.org/v2/fedora
kinds='application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json'
get() { curl -fsSL --retry 3 -H "Accept: $kinds" "$1"; }

digest=$(get "$api/manifests/43" | jq -r '[.manifests[] | select(.platform.architecture == "amd64")][0].digest')
mkdir -p "$root"
for layer in $(get "$api/manifests/$digest" | jq -r '.layers[].digest'); do
    get "$api/blobs/$layer" >"$root.layer"
    tar -xf "$root.layer" -C "$root"
done
rm -f "$root.layer"
[ -x "$root/usr/bin/dnf" ] || { echo "FAIL: no Fedora was unpacked into $root" >&2; exit 1; }
