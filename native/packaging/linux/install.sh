#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Installs this folder for the current user: ~/.local/opt/lucid-agent-rust and one menu entry.
# It touches nothing of an installed Lucid Agent. `./install.sh --remove` takes both away again, and the copy of the
# engine that the app makes for agents that outlive it. Sessions and settings are kept.
# It links ~/.local/bin/lucid to the terminal command only when there is no `lucid` yet.
set -eu
[ -n "${HOME:-}" ] || { echo "HOME is not set, so there is no place to install to." >&2; exit 1; }
data=${XDG_DATA_HOME:-$HOME/.local/share}
dest=$HOME/.local/opt/lucid-agent-rust
entry=$data/applications/lucid-agent-rust.desktop
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
cli=$dest/resources/repo/bin/lucid
link=$HOME/.local/bin/lucid
# Whether the link is the one this script made.
ours() { [ -L "$link" ] && [ "$(readlink "$link")" = "$cli" ]; }

# A running app still reads its folder.
for exe in /proc/[0-9]*/exe; do
    case $(readlink "$exe" 2>/dev/null || true) in
    "$dest"/*) echo "Lucid Agent (Rust) is open. Quit it, then run this again." >&2; exit 1 ;;
    esac
done
# A copy made from a read-only folder is read-only too, and could not be deleted.
remove() {
    for d; do [ ! -d "$d" ] || [ -L "$d" ] || chmod -R u+w -- "$d"; done
    rm -rf -- "$@"
}
if [ "${1:-}" = --remove ]; then
    remove "$dest" "$dest.new" "$entry" "${XDG_CONFIG_HOME:-$HOME/.config}/LucidAgentIDE-5329/lane-runtime"
    ! ours || rm -f -- "$link"
    echo "Removed. Your sessions and settings are kept."
    exit 0
fi
[ "$here" != "$dest" ] || { echo "This is the installed copy; run install.sh from the unpacked download." >&2; exit 1; }
# Copied beside the old one first, so a full disk leaves the old one as it was.
remove "$dest.new"
mkdir -p -- "$dest.new" "$data/applications"
cp -R -- "$here/." "$dest.new/"
remove "$dest"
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
# A `lucid` of the user, or of an installed Lucid Agent, is neither replaced nor hidden.
if ours; then
    :
elif [ -e "$link" ] || [ -L "$link" ] || command -v lucid >/dev/null; then
    echo "There is a lucid command already, and it stays. This one is $cli"
else
    mkdir -p -- "$HOME/.local/bin"
    ln -s -- "$cli" "$link"
    echo "In a terminal: $link"
fi
