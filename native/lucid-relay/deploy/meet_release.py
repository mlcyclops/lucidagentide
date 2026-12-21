#!/usr/bin/env python3
# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""Build and check Meet release media. Run this trusted tool separately from the media.

Use `pages` on the reviewed page tree, then `sign` on the target OS with its
approved page digest, clean build and external keys. Distribute the resulting
inventory digest independently. Preflight authenticates files without executing
the payload or checking the target loader. It cannot replace target verification.
`stage` copies into a fresh content-addressed
folder and checks the target loader; `activate` switches only the program link,
never state or services. `current --start` is the service start gate: it
authenticates the active release's files, not the host loader bytes, so a host
library update never stops the relay from starting. `adopt` keeps a verified
copy of a program installed before signed releases, and `restore` puts it back.
"""
import argparse
import hashlib
from http.client import HTTPSConnection
import json
import mmap
import os
from pathlib import Path
import platform
import re
import shutil
import ssl
import stat
import subprocess
import sys
import tempfile


PAGES = {
    "guest": ("index.html", "guest.js", "guest.css", "guest-logic.mjs", "verified.html", "verified.js"),
    "web": ("index.html", "web.js", "web.css", "web-logic.mjs", "sso-done.html", "sso-done.js"),
    "web-common": ("lucid-crypto.js", "call-engine.js"),
    "vendor/livekit": ("livekit-client.umd.js", "livekit-client.e2ee.worker.js", "LICENSE"),
}
ASSETS = tuple(f"{folder}/{name}" for folder, names in PAGES.items() for name in names)
PROGRAM = "lucid-relay.exe" if os.name == "nt" else "lucid-relay"
INVENTORY = "inventory.json"
SIGNATURE = "inventory.sig"
LEGACY = "legacy"
FORBIDDEN = (b"LUCID_LIVE_CHECK_SEAT_DAY_SECONDS", b"lucid-live-check-clock", b"LUCID_LICENSE_DEV",
             b"lucid-dev-license", b"lucid-lab-witness")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def canonical(value):
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def regular(path):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_size and not linked(info), f"not a regular nonempty file: {path}")
    return path


def linked(info):
    return stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT


def digest(path):
    h = hashlib.sha256()
    with regular(path).open("rb") as src:
        for chunk in iter(lambda: src.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def file_set(root):
    require(not linked(root.lstat()) and root.is_dir(), f"not a real directory: {root}")
    for entry in root.iterdir():
        if entry.is_dir():
            yield entry
            yield from file_set(entry)
        else:
            yield regular(entry)


def check_tree(root, names):
    expected = {root / name for name in names}
    expected.update(parent for name in names for parent in (root / name).parents if root in parent.parents)
    require(set(file_set(root)) == expected, f"incomplete or unexpected release files under {root}")


def page_digest(root):
    for folder, names in PAGES.items():
        check_tree(root / folder, names)
    require(not linked((root / "vendor").lstat()), "linked vendor folder")
    return hashlib.sha256(canonical({name: digest(root / name) for name in ASSETS})).hexdigest()


def served_pages(root, files, guest, member, ca):
    context = ssl.create_default_context(cafile=str(regular(ca)))
    for host, prefix, folder in ((guest, "/g/", "guest"), (member, "/w/", "web")):
        require(host and "/" not in host and "@" not in host, "expected a TLS host:port")
        for group in (folder, "web-common", "vendor/livekit"):
            for name in PAGES[group]:
                if name == "LICENSE":
                    continue
                asset = root / group / name
                route = prefix + ("vendor/livekit/" if group == "vendor/livekit" else "")
                route += "" if name == "index.html" else name.removesuffix(".html")
                connection = HTTPSConnection(host, timeout=10, context=context)
                try:
                    connection.request("GET", route, headers={"Accept-Encoding": "identity"})
                    response = connection.getresponse()
                    require(response.status == 200 and hashlib.sha256(response.read(asset.stat().st_size + 1)).hexdigest() == files[f"{group}/{name}"],
                            f"served content mismatch: {route}")
                finally:
                    connection.close()


def target():
    arch = {"amd64": "x86_64", "arm64": "aarch64"}.get(platform.machine().lower(), platform.machine().lower())
    require(arch in ("x86_64", "aarch64") and sys.platform in ("linux", "win32"), "unsupported release target")
    return arch + ("-pc-windows-msvc" if os.name == "nt" else "-unknown-linux-gnu")


def inspect_build(root, profile, revision, dlls, container=None):
    binary = regular(root / PROGRAM).resolve()
    features = "fips" if profile == "high" else ""
    marker = f"lucid-relay-build-v1:release:{target()}:{features}:end"
    with binary.open("rb") as stream, mmap.mmap(stream.fileno(), 0, access=mmap.ACCESS_READ) as data:
        require(data[:2] == b"MZ" if os.name == "nt" else data[:4] == b"\x7fELF", "not a native relay")
        require(data.find(marker.encode()) >= 0 and all(data.find(word) < 0 for word in FORBIDDEN),
                "wrong build identity or forbidden lab feature")
    # The signed payload and installed dependencies are checked before this probe.
    command = ["docker", "start", "--attach", container] if container else [binary, "--version", "--loader-paths"]
    result = subprocess.run(command, cwd=root, check=True, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=30)
    if container:
        status = subprocess.check_output(["docker", "inspect", "--format", "{{.State.ExitCode}}", container], timeout=15)
        require(status.strip() == b"0", "image relay could not start")
    first, identity, modules = result.stdout.decode().splitlines()
    version = first.removeprefix("lucid-relay ")
    require(re.fullmatch(r"\d+\.\d+\.\d+", version), "invalid version")
    require(re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", revision), "full revision required")
    build = {"format": marker, "version": version, "target": target(), "profile": "release", "features": features,
             "extraRustflags": False, "optLevel": "3", "debugAssertions": False, "revision": revision,
             "clean": True, "lockSha256": digest(root / "Cargo.lock"), "provider": "aws-lc-fips" if features else "aws-lc"}
    require(canonical(json.loads(identity)) == canonical(build), "unapproved build, flags, revision or lockfile")
    if container:
        paths = {Path(path) for path in json.loads(modules)}
        binary = Path("/opt/lucid-meet/lucid-relay")
    else:
        paths = {Path(path).resolve(strict=True) for path in json.loads(modules)}
    require(binary in paths, "loader did not identify the running program")
    paths.remove(binary)
    for name in dlls:
        dll = (root / name).resolve()
        require(dll in paths, f"unused or shadowed loader dependency: {name}")
        paths.remove(dll)
    if os.name == "nt" and profile == "high":
        require(any(re.search(r"aws[_-]?lc|crypto", name, re.I) for name in dlls),
                "High Windows releases require their matching provider DLL")
    require(paths, "missing system loader inventory")
    return build, paths


def system_hashes(paths, container=None):
    roots = ([Path(os.environ["SystemRoot"]) / "System32"] if os.name == "nt"
             else [Path("/usr/lib"), Path("/usr/lib64"), Path("/lib"), Path("/lib64")])
    result = {}
    for path in paths:
        require(".." not in path.parts and any(path.is_relative_to(root) for root in roots),
                f"non-system dependency must be packaged: {path.name}")
        if container:
            with tempfile.TemporaryDirectory() as temp:
                copy = Path(temp) / "loader"
                subprocess.run(["docker", "cp", f"{container}:{path}", copy], check=True, timeout=30)
                result[str(path)] = digest(copy)
        else:
            require(path.resolve(strict=True) == path, "redirected loader dependency")
            result[str(path)] = digest(path)
    return result


def payload_names(dlls):
    require(isinstance(dlls, list) and len(set(dlls)) == len(dlls), "bad dependency list")
    for name in dlls:
        require(os.name == "nt" and re.fullmatch(r"[A-Za-z0-9_+-][A-Za-z0-9_.+-]*\.[dD][lL][lL]", name),
                "invalid dependency name")
    return [PROGRAM, "Cargo.lock", *ASSETS, *dlls]


def verify_signature(root, key, raw):
    checked = subprocess.run(["openssl", "dgst", "-sha256", "-verify", regular(key), "-signature", regular(root / SIGNATURE)],
                             input=raw, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=15)
    require(checked.returncode == 0, "inventory signature does not verify with the trusted key")


def copy_file(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(regular(src), dst)
    dst.chmod(0o755 if dst.name == PROGRAM else 0o644)


def sign(args, root):
    require(page_digest(args.pages) == args.pages_sha256, "unapproved browser assets")
    dlls = sorted(path.name for path in args.dll)
    names = payload_names(dlls)
    copy_file(args.binary, root / PROGRAM)
    copy_file(args.lock, root / "Cargo.lock")
    for path in args.dll:
        copy_file(path, root / path.name)
    for name in ASSETS:
        copy_file(args.pages / name, root / name)
    require(page_digest(root) == args.pages_sha256, "browser assets changed while packaging")
    build, paths = inspect_build(root, args.profile, args.revision, dlls)
    system = system_hashes(paths)
    raw = canonical({"format": "lucid-meet-release-v1", "profile": args.profile, "build": build,
                     "dlls": dlls, "system": system, "files": {name: digest(root / name) for name in names}})
    (root / INVENTORY).write_bytes(raw)
    subprocess.run(["openssl", "dgst", "-sha256", "-sign", regular(args.signing_key), "-out", root / SIGNATURE],
                   input=raw, check=True, timeout=30)
    verify_signature(root, args.key, raw)
    return hashlib.sha256(raw).hexdigest()


def verify(root, key, pin, profile, probe=True, container=None):
    require(re.fullmatch("[0-9a-f]{64}", pin), "expected the approved SHA-256 of inventory.json")
    raw = regular(root / INVENTORY).read_bytes()
    require(hashlib.sha256(raw).hexdigest() == pin, "unapproved release inventory")
    verify_signature(root, key, raw)
    manifest = json.loads(raw)
    require(canonical(manifest) == raw and manifest["format"] == "lucid-meet-release-v1"
            and manifest["profile"] == profile, "invalid inventory or wrong profile")
    names = payload_names(manifest["dlls"])
    check_tree(root, [*names, INVENTORY, SIGNATURE])
    require(manifest["files"] == {name: digest(root / name) for name in names}, "release file digest mismatch")
    if probe:
        expected = manifest["system"]
        require(expected and system_hashes(map(Path, expected), container) == expected, "system loader digest mismatch")
        build, paths = inspect_build(root, profile, manifest["build"]["revision"], manifest["dlls"], container)
        require(build == manifest["build"] and paths == set(map(Path, expected)),
                "installed relay identity or loader mismatch")
    return manifest["files"]


def verify_image(pin, key):
    # Keep the verifier and its trust root off the runtime image. Inspect the exact
    # unstarted container, then probe only those verified bytes with no network.
    require(re.fullmatch("[0-9a-f]{64}", pin), "invalid image inventory id")
    container = subprocess.check_output(["docker", "create", "--read-only", "--network", "none", "--pull", "never",
                                         "--entrypoint", "/opt/lucid-meet/lucid-relay", "lucid-relay-local:" + pin,
                                         "--version", "--loader-paths"], text=True, timeout=30).strip()
    require(re.fullmatch("[0-9a-f]{64}", container), "invalid release container id")
    try:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "payload"
            subprocess.run(["docker", "cp", container + ":/opt/lucid-meet", root], check=True, timeout=60)
            verify(root, key, pin, "standard", container=container)
    finally:
        subprocess.run(["docker", "rm", "-f", container], check=True, stdout=subprocess.DEVNULL, timeout=15)


def preflight(args):
    files = verify(args.media, args.key, args.pin, args.profile, probe=False)
    if args.pages:
        approved = hashlib.sha256(canonical({name: files[name] for name in ASSETS})).hexdigest()
        require(page_digest(args.pages) == approved, "installation kit has different browser assets")
    if args.binary:
        require(digest(args.binary) == files[PROGRAM], "installer program differs from signed media")
    return files


def stage(args):
    # Docker validates the loader in the target image, not on its build host.
    probe = args.action != "image-context"
    files = preflight(args)
    pin = args.pin
    dest = args.out / pin
    args.out.mkdir(parents=True, exist_ok=True)
    require(not linked(args.out.lstat()), "linked release store")
    if not dest.exists():
        with tempfile.TemporaryDirectory(dir=args.out) as temp:
            root = Path(temp) / "payload"
            for name in [*files, INVENTORY, SIGNATURE]:
                copy_file(args.media / name, root / name)
            verify(root, args.key, pin, args.profile, probe)
            root.rename(dest)
    verify(dest, args.key, pin, args.profile, probe)


def activate(store, key, pin, profile):
    # `stage` proved the release against this host's loader. Activation and the start gate authenticate
    # the files only, so a later host library update blocks neither a start nor a rollback.
    require(os.name == "posix" and not linked(store.lstat()), "activation needs a local Linux release store")
    require(re.fullmatch("[0-9a-f]{64}", pin), "invalid release id")
    verify(store / pin, key, pin, profile, probe=False)
    link = store.parent / PROGRAM
    if link.exists() and not link.is_symlink():
        sha = digest(regular(link))
        backup = store.parent / LEGACY / sha / PROGRAM
        require(backup.exists() and digest(regular(backup)) == sha, "back up and retire the unmanaged executable first (adopt)")
    with tempfile.TemporaryDirectory(dir=store.parent) as temp:
        new = Path(temp) / PROGRAM
        new.symlink_to(Path(store.name) / pin / PROGRAM)
        new.replace(link)


def legacy_program(store):
    # A program installed before signed releases: a regular file the installer (root) owns, writable by no one else.
    require(os.name == "posix", "adoption needs a local Linux installation")
    program = store.parent / PROGRAM
    info = program.lstat()
    require(stat.S_ISREG(info.st_mode) and info.st_size and info.st_uid in (0, os.geteuid())
            and not info.st_mode & 0o022, "unmanaged installation is not a protected program file; validate a restore point first")
    return program


def adopt(store):
    """Keep a verified copy of a program installed before signed releases as its restore point, so activation
    may replace it and a failed start may put it back. Prints its SHA-256."""
    program = legacy_program(store)
    sha = digest(program)
    folder = store.parent / LEGACY / sha
    if not folder.exists():
        (store.parent / LEGACY).mkdir(mode=0o755, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=store.parent / LEGACY) as temp:
            copy = Path(temp) / sha
            copy_file(program, copy / PROGRAM)
            require(digest(copy / PROGRAM) == sha, "the program changed while adopting it")
            copy.chmod(0o755)
            copy.rename(folder)
    require(digest(regular(folder / PROGRAM)) == sha and digest(program) == sha, "the program changed while adopting it")
    return sha


def restore(store, sha):
    """Put an adopted program back in place of the release link (the rollback of a first signed install)."""
    require(os.name == "posix" and re.fullmatch("[0-9a-f]{64}", sha), "invalid adopted program id")
    backup = regular(store.parent / LEGACY / sha / PROGRAM)
    require(digest(backup) == sha, "the adopted program changed")
    with tempfile.TemporaryDirectory(dir=store.parent) as temp:
        new = Path(temp) / PROGRAM
        copy_file(backup, new)
        require(digest(new) == sha, "the adopted program changed")
        new.replace(store.parent / PROGRAM)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("pages").add_argument("--pages", type=Path, required=True)
    image = sub.add_parser("verify-image")
    image.add_argument("--pin", required=True)
    image.add_argument("--key", type=Path, required=True)
    for action in ("sign", "verify", "preflight", "stage", "image-context", "activate", "current", "adopt", "restore"):
        cmd = sub.add_parser(action)
        cmd.add_argument("--key", type=Path, required=True, help="independently trusted public PEM")
        cmd.add_argument("--profile", choices=("standard", "high"), required=True)
        if action == "current":
            cmd.add_argument("--pin-file", type=Path, help="also enforce the independently approved inventory")
            cmd.add_argument("--start", action="store_true",
                             help="the service start gate: signature, approved inventory and file digests, not the host loader")
        elif action == "restore":
            cmd.add_argument("--legacy", required=True, help="SHA-256 of the adopted program to put back")
        elif action not in ("sign", "adopt"):
            cmd.add_argument("--pin", required=True, help="approved inventory SHA-256 (hex)")
        if action in ("preflight", "stage", "image-context", "verify"):
            cmd.add_argument("--media", type=Path, required=True)
        if action == "verify":
            cmd.add_argument("--served", nargs=3, metavar=("GUEST_HOST:PORT", "WEB_HOST:PORT", "CA_PEM"),
                             help="compare both HTTPS listeners to the authenticated files")
        elif action != "preflight":
            cmd.add_argument("--out", type=Path, required=True, help="new media folder (sign) or release store")
        if action in ("preflight", "stage", "image-context", "sign"):
            cmd.add_argument("--binary", type=Path, required=action != "preflight")
            cmd.add_argument("--pages", type=Path, required=action == "sign")
        if action == "sign":
            cmd.add_argument("--pages-sha256", required=True)
            cmd.add_argument("--lock", type=Path, required=True)
            cmd.add_argument("--revision", required=True)
            cmd.add_argument("--dll", type=Path, action="append", default=[])
            cmd.add_argument("--signing-key", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o022)
    if args.action == "pages":
        print(page_digest(args.pages))
    elif args.action == "verify-image":
        verify_image(args.pin, args.key)
    elif args.action == "sign":
        require(not args.out.exists(), "refusing to overwrite release media")
        with tempfile.TemporaryDirectory(dir=args.out.parent) as temp:
            root = Path(temp) / "payload"
            pin = sign(args, root)
            verify(root, args.key, pin, args.profile)
            root.rename(args.out)
            print(pin)
    elif args.action == "current":
        link = args.out.parent / PROGRAM
        require(link.is_symlink() and not linked(args.out.lstat()), "unmanaged installation; validate a restore point first")
        destination = link.readlink()
        pin = destination.parent.name
        require(destination == Path(args.out.name) / pin / PROGRAM, "invalid active release link")
        if args.pin_file:
            require(regular(args.pin_file).read_text().strip() == pin, "installed release not approved")
        verify(args.out / pin, args.key, pin, args.profile, probe=not args.start)
        print(pin)
    elif args.action == "activate":
        activate(args.out, args.key, args.pin, args.profile)
    elif args.action == "adopt":
        print(adopt(args.out))
    elif args.action == "restore":
        restore(args.out, args.legacy)
    elif args.action == "verify":
        files = verify(args.media, args.key, args.pin, args.profile)
        if args.served:
            guest, member, ca = args.served
            served_pages(args.media, files, guest, member, Path(ca))
    elif args.action == "preflight":
        preflight(args)
    else:
        stage(args)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, TypeError, KeyError, subprocess.SubprocessError) as exc:
        sys.exit(f"release refused: {exc}")
