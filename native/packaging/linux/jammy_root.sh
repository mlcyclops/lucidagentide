#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# usage: jammy_root.sh <new folder>   (as root)
#
# Unpacks Ubuntu 22.04's base root folder there, to test the deb on the oldest supported system by chroot, on a runner
# that can run no container.
set -eu
root=$1
from=https://cdimage.ubuntu.com/ubuntu-base/releases/22.04/release
name=ubuntu-base-22.04.5-base-amd64.tar.gz
mkdir -p "$root"
curl -fsSL --retry 3 -o "$root.tar.gz" "$from/$name"
want=$(curl -fsSL --retry 3 "$from/SHA256SUMS" | grep " [*]$name\$" | cut -d' ' -f1)
echo "$want  $root.tar.gz" | sha256sum -c -
tar -xzf "$root.tar.gz" -C "$root"
rm -f "$root.tar.gz"
# A chroot that may mount nothing and make no device: a plain file takes the output, apt keeps its rights, and the
# names of the network's servers come along.
: >"$root/dev/null"
chmod 666 "$root/dev/null"
echo 'APT::Sandbox::User "root";' >"$root/etc/apt/apt.conf.d/90no-sandbox"
cp /etc/resolv.conf "$root/etc/resolv.conf"
