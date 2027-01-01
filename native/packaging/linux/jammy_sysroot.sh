#!/bin/sh
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# usage: jammy_sysroot.sh <new folder>
#
# For building the Linux release on a newer Ubuntu than the oldest one it has to run on (22.04, glibc 2.35): puts
# 22.04's libraries and headers into <new folder>/root and a compiler that links against them beside it, and prints
# the variables a build needs, for $GITHUB_ENV. The build's own tools stay the machine's. The packages come signed from
# Ubuntu's mirror (the machine's archive keyring) and are only unpacked, so it needs no root and no container.
set -eu
dir=$(mkdir -p "$1" && cd "$1" && pwd)
root=$dir/root
apt=$dir/apt
mkdir -p "$root" "$apt/state/lists/partial" "$apt/cache/archives/partial" "$dir/bin"
: >"$apt/status"
for pocket in jammy jammy-updates; do
    echo "deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] http://archive.ubuntu.com/ubuntu $pocket main universe"
done >"$apt/sources.list"
echo "deb [signed-by=/usr/share/keyrings/ubuntu-archive-keyring.gpg] http://security.ubuntu.com/ubuntu jammy-security main universe" \
    >>"$apt/sources.list"
get() {
    apt-get -o Dir::Etc::sourcelist="$apt/sources.list" -o Dir::Etc::sourceparts=- -o Dir::Etc::preferencesparts=- \
        -o Dir::State="$apt/state" -o Dir::State::status="$apt/status" -o Dir::Cache="$apt/cache" \
        -o APT::Architecture=amd64 -o APT::Architectures=amd64 -o Debug::NoLocking=1 "$@" >&2
}
get update
# What the program, liblucid_webview.so and the small programs are compiled and linked against (ci's image has the
# same for 24.04).
get install --download-only -y --no-install-recommends \
    libc6-dev libstdc++-11-dev libwebkit2gtk-4.1-dev libasound2-dev libssl-dev libfontconfig-dev libdbus-1-dev \
    libx11-dev libxcursor-dev libxrandr-dev libxi-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
    libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libgl-dev libegl-dev
for deb in "$apt/cache/archives"/*.deb; do
    dpkg-deb -x "$deb" "$root"
done
# A link to an absolute path would lead out of the folder, to the newer library of this machine.
find "$root" -type l -lname '/*' | while IFS= read -r link; do
    target=$root$(readlink "$link")
    ln -sfn "$(realpath -m -s --relative-to="${link%/*}" "$target")" "$link"
done
[ -e "$root/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so" ] || { echo "FAIL: no WebKitGTK in $root" >&2; exit 1; }

for tool in gcc g++; do
    # What a header writes of itself into a program (asserts) must not name this machine's folder.
    # --sysroot alone links this machine's glibc: gcc looks in its own ../../../x86_64-linux-gnu before the sysroot
    # (-B puts the sysroot first), and Rust's own linker (lld) has to be told the sysroot too.
    printf '#!/bin/sh\nexec %s --sysroot=%s -Wl,--sysroot=%s -B%s/usr/lib/x86_64-linux-gnu/ -B%s/lib/x86_64-linux-gnu/ -ffile-prefix-map=%s=/jammy "$@"\n' "$tool" "$root" "$root" "$root" "$root" "$dir" >"$dir/bin/jammy-$tool"
    chmod +x "$dir/bin/jammy-$tool"
done
# A program writes a library folder down to load from it later (x11-dl): that one is the system's, without the prefix.
cat >"$dir/bin/pkg-config" <<WRAPPER
#!/bin/sh
out=\$(pkg-config "\$@") || exit
case "\$*" in *--variable=libdir*) printf '%s\\n' "\$out" | sed "s|^$root||" ;; *) printf '%s\\n' "\$out" ;; esac
WRAPPER
chmod +x "$dir/bin/pkg-config"
# A program that starts another one asks for a newer glibc when it was linked against this machine's.
echo 'fn main() { let _ = std::process::Command::new("true").status(); }' >"$dir/probe.rs"
rustc -C linker="$dir/bin/jammy-gcc" "$dir/probe.rs" -o "$dir/probe" >&2
if readelf --wide --version-info "$dir/probe" | grep -Eq 'Name: GLIBC_2\.(3[6-9]|[4-9][0-9])'; then
    echo "FAIL: linking against $root still asks for a newer glibc" >&2
    # What it linked.
    rustc -C linker="$dir/bin/jammy-gcc" -C link-arg=-Wl,--trace "$dir/probe.rs" -o "$dir/probe" 2>&1 | grep -E 'libc\.so|libc_nonshared|crt1' >&2 || true
    exit 1
fi
cat <<EOF
CC=$dir/bin/jammy-gcc
CXX=$dir/bin/jammy-g++
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=$dir/bin/jammy-gcc
PKG_CONFIG=$dir/bin/pkg-config
PKG_CONFIG_SYSROOT_DIR=$root
PKG_CONFIG_LIBDIR=$root/usr/lib/x86_64-linux-gnu/pkgconfig:$root/usr/lib/pkgconfig:$root/usr/share/pkgconfig
BINDGEN_EXTRA_CLANG_ARGS=--sysroot=$root
EOF
