#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Installs this folder for the current user: ~/.local/opt/lucid-agent-rust and one menu entry.
# It touches nothing of an installed Lucid Agent. `./install.sh --remove` takes both away again.
set -eu
data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=$HOME/.local/opt/lucid-agent-rust
entry=$data/applications/lucid-agent-rust.desktop
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)

# A running app still reads its folder.
for exe in /proc/[0-9]*/exe; do
    case $(readlink "$exe" 2>/dev/null || true) in
    "$dest"/*) echo "Lucid Agent (Rust) is open. Quit it, then run this again." >&2; exit 1 ;;
    esac
done
if [ "${1:-}" = --remove ]; then
    rm -rf -- "$dest" "$entry"
    echo "Removed. Your sessions and settings are kept."
    exit 0
fi
[ "$here" != "$dest" ] || { echo "This is the installed copy; run install.sh from the unpacked download." >&2; exit 1; }
# Copied beside the old one first, so a full disk leaves the old one as it was.
rm -rf -- "$dest.new"
mkdir -p -- "$dest.new" "$data/applications"
cp -R -- "$here/." "$dest.new/"
rm -rf -- "$dest"
mv -- "$dest.new" "$dest"
# Desktop Entry strings: the program in quotes, with \ " ` $ escaped and % doubled. The values are read as
# strings first, so each backslash there is written twice.
quoted=$(printf %s "$dest/lucid-app" | sed -e 's/[\\"`$]/\\&/g' -e 's/\\/\\\\/g' -e 's/%/%%/g')
icon=$(printf %s "$dest/icon.svg" | sed 's/\\/\\\\/g')
cat > "$entry" <<END
[Desktop Entry]
Type=Application
Name=Lucid Agent (Rust)
Comment=The Rust version of Lucid Agent
Exec="$quoted"
Icon=$icon
Categories=Development;
Terminal=false
END
if command -v ldconfig >/dev/null && ! PATH=$PATH:/sbin:/usr/sbin ldconfig -p | grep -q 'libxkbcommon-x11\.so'; then
    echo "The app also needs libxkbcommon-x11, which is not installed (Debian, Ubuntu: libxkbcommon-x11-0)." >&2
fi
echo "Installed in $dest. Start \"Lucid Agent (Rust)\" from the menu."
