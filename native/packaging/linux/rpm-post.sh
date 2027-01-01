#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# The rpm's %post. On an upgrade from the released Electron app its %postun runs next and takes the alternative
# `/usr/bin/lucidagentide-desktop` out of the group. That path was never one, so the command fails and dnf reports
# the whole upgrade as failed. It is made one here; after-install.sh, the %posttrans, then takes the group away.
set -e
name=lucidagentide-desktop
# $1 is 2 or more on an upgrade, and only the released app leaves its program registered.
if [ "${1:-1}" -ge 2 ] && command -v update-alternatives >/dev/null 2>&1 &&
    update-alternatives --display "$name" 2>/dev/null | grep -q "^/opt/LucidAgentIDE/$name "; then
    update-alternatives --install "/usr/bin/$name" "$name" "/usr/bin/$name" 1 || true
fi
