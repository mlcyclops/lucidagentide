#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# The deb's postrm and the rpm's %postun. The package manager takes the files and the command away; the databases that
# named the app are written again. rpm keeps a folder that no package owns, so a removal (not an upgrade: rpm gives 0,
# dpkg "remove") also takes the app's empty folders.
set -e
case ${1:-} in
0 | remove)
    if [ -d /opt/LucidAgentIDE ]; then
        find /opt/LucidAgentIDE -depth -type d -empty -delete || true
    fi
    ;;
esac
if command -v update-mime-database >/dev/null 2>&1; then
    update-mime-database /usr/share/mime || true
fi
if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database /usr/share/applications || true
fi
