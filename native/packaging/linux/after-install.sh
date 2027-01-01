#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# The deb's postinst and the rpm's %posttrans: each runs after the removal script of the package that was there,
# which takes the command away.
set -e
program=/opt/LucidAgentIDE/lucidagentide-desktop
# The released Electron app made the command an alternative, which its removal script leaves registered. Taken out
# first (with the choice rpm-post.sh adds, should it be left): removing it takes the command with it.
if command -v update-alternatives >/dev/null 2>&1; then
    for choice in "$program" /usr/bin/lucidagentide-desktop; do
        update-alternatives --remove lucidagentide-desktop "$choice" >/dev/null 2>&1 || true
    done
fi
ln -sfn "$program" /usr/bin/lucidagentide-desktop
if command -v update-mime-database >/dev/null 2>&1; then
    update-mime-database /usr/share/mime || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications || true
fi
