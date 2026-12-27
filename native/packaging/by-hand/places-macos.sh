#!/bin/bash
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# Prints what a LUCID can leave in the system of a Mac, and the files both apps share. It only reads: nothing is
# written, started or stopped. Run it before the first start of Lucid Agent (Rust) and after you closed it:
#   bash places-macos.sh > before.txt        ...        bash places-macos.sh > after.txt
#   diff before.txt after.txt
# and send both files. No key or setting is printed: of the shared files only size, time and checksum.
set -u
H=$HOME
files() { # every file under $1 with its checksum
    echo "[$1]"
    [ -d "$H/$1" ] && (cd "$H" && find "$1" -type f 2>/dev/null | sort | while IFS= read -r f; do
        echo "  $f  $(shasum -a 256 "$f" 2>/dev/null | cut -c1-16)"
    done)
}
files "Library/LaunchAgents"
echo "[LaunchAgents with lucid in the name: what they start]"
for f in "$H"/Library/LaunchAgents/*[Ll][Uu][Cc][Ii][Dd]*.plist; do
    [ -f "$f" ] && echo "  $f: $(/usr/bin/plutil -extract ProgramArguments json -o - "$f" 2>/dev/null)"
done
echo "[launchctl list, lucid]"
launchctl list 2>/dev/null | grep -i lucid | awk '{print "  " $3 "  (last exit " $2 ")"}'
files "Library/Application Support/Google/Chrome/NativeMessagingHosts"
files "Library/Application Support/Chromium/NativeMessagingHosts"
echo "[browser host manifests: what they start]"
find "$H/Library/Application Support" -path '*NativeMessagingHosts/*.json' 2>/dev/null | sort | while IFS= read -r f; do
    echo "  $f: $(grep -o '"path": *"[^"]*"' "$f")"
done
echo "[apps that open lucid: links]"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -dump 2>/dev/null |
    awk '/^path:/ { p = $0 } /lucid:/ { print "  " p }' | sort -u
echo "[login items]"
echo "  $(perl -e 'alarm 10; exec @ARGV' osascript -e 'tell application "System Events" to get the name of every login item' 2>&1 | head -1)"
echo "[data folders of LUCID]"
ls -d "$H/Library/Application Support/"*[Ll][Uu][Cc][Ii][Dd]* 2>/dev/null | sed 's/^/  /'
echo "[shared files in ~/.omp: bytes, changed, checksum]"
for f in lucid-gui.json lucid-engine-vault/secrets.v1.json lucid-scheduled-jobs.json browser-relay/installs.json; do
    if [ -f "$H/.omp/$f" ]; then
        echo "  $f  $(stat -f '%z  %Sm' -t '%Y-%m-%d %H:%M:%S' "$H/.omp/$f")  $(shasum -a 256 "$H/.omp/$f" | cut -c1-16)"
    else
        echo "  $f  (not there)"
    fi
done
echo "[backups made by Lucid Agent (Rust)]"
ls -d "$H"/.omp/lucid-preview-backup-* 2>/dev/null | sed 's/^/  /'
