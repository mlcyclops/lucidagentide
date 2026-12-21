# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""Offline release drill: disposable keys, page trees and stores. Never touch a service."""
import argparse
import hashlib
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest

import meet_release as release


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.pages = self.base / "pages"
        for name in release.ASSETS:
            path = self.pages / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(name, encoding="utf-8")

    def cli(self, *args, refused=None):
        result = subprocess.run([sys.executable, "-I", release.__file__, *args], capture_output=True, text=True, timeout=60)
        if refused is None:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(refused, result.stderr)
        return result.stdout.strip()

    def keys(self, name):
        private, public = self.base / name, self.base / (name + ".pem")
        subprocess.run(["openssl", "genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256", "-out", private], check=True)
        subprocess.run(["openssl", "pkey", "-in", private, "-pubout", "-out", public], check=True)
        return private, public


class PageTests(ReleaseTest):
    def test_kit_requires_both_clients_shared_scripts_worker_and_license(self):
        approved = release.page_digest(self.pages)
        for name in ("guest/verified.html", "web/sso-done.js", "web-common/call-engine.js",
                     "vendor/livekit/livekit-client.e2ee.worker.js", "vendor/livekit/LICENSE"):
            path = self.pages / name
            old = path.read_bytes()
            path.unlink()
            with self.assertRaises(ValueError):
                release.page_digest(self.pages)
            path.touch()
            with self.assertRaises(ValueError):
                release.page_digest(self.pages)
            path.write_bytes(b"stale")
            self.assertNotEqual(release.page_digest(self.pages), approved)
            path.write_bytes(old)
        (self.pages / "guest/livekit-client.umd.js").write_bytes(b"obsolete")
        with self.assertRaises(ValueError):
            release.page_digest(self.pages)

    def signed_release(self, root, signing_key, loader="0" * 64):
        """A well-formed signed release of stand-in files (no native program), its inventory SHA-256."""
        for name in release.payload_names([]):
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(name.encode() if name in release.ASSETS else b"stand-in " + name.encode())
        raw = release.canonical({"format": "lucid-meet-release-v1", "profile": "standard", "build": {"revision": "0" * 40},
                                 "dlls": [], "system": {"/usr/lib/stand-in-loader.so": loader},
                                 "files": {name: release.digest(root / name) for name in release.payload_names([])}})
        (root / release.INVENTORY).write_bytes(raw)
        subprocess.run(["openssl", "dgst", "-sha256", "-sign", signing_key, "-out", root / release.SIGNATURE],
                       input=raw, check=True)
        return hashlib.sha256(raw).hexdigest()

    def test_bad_signature_fails_even_if_digest_matches(self):
        _, key = self.keys("trusted")
        other, _ = self.keys("other")
        media = self.base / "media"
        pin = self.signed_release(media, other)
        self.cli("verify", "--media", media, "--key", key, "--pin", pin, "--profile", "standard",
                 refused="inventory signature does not verify with the trusted key")

    @unittest.skipUnless(os.name == "posix", "release links and adoption are Linux installation steps")
    def test_start_gate_ignores_host_loader_bytes_and_adoption_keeps_a_restore_point(self):
        private, key = self.keys("trusted")
        trust = ["--key", key, "--profile", "standard"]
        store = self.base / "opt" / "releases"
        store.mkdir(parents=True)
        pin = self.signed_release(store / "pending", private)
        (store / "pending").rename(store / pin)
        program = self.base / "opt" / release.PROGRAM
        # A program installed before signed releases: refused by activation until adopted.
        program.write_bytes(b"pre-release program")
        program.chmod(0o755)
        self.cli("activate", *trust, "--out", store, "--pin", pin, refused="adopt")
        legacy = self.cli("adopt", *trust, "--out", store)
        self.assertEqual(legacy, hashlib.sha256(b"pre-release program").hexdigest())
        self.cli("activate", *trust, "--out", store, "--pin", pin)
        self.assertTrue(program.is_symlink())
        # The stand-in loader digest matches nothing on this host: only the start gate passes.
        self.assertEqual(self.cli("current", *trust, "--out", store, "--start"), pin)
        self.cli("current", *trust, "--out", store, refused="release refused")
        pin_file = self.base / "meet.sha256"
        pin_file.write_text("f" * 64 + "\n")
        self.cli("current", *trust, "--out", store, "--start", "--pin-file", pin_file, refused="installed release not approved")
        (store / pin / "web/web.js").write_bytes(b"tampered")
        self.cli("current", *trust, "--out", store, "--start", refused="digest mismatch")
        self.cli("restore", *trust, "--out", store, "--legacy", legacy)
        self.assertFalse(program.is_symlink())
        self.assertEqual(program.read_bytes(), b"pre-release program")
        program.chmod(0o777)
        self.cli("adopt", *trust, "--out", store, refused="not a protected program file")

    def test_https_both_ports_must_serve_the_approved_worker(self):
        private, _ = self.keys("server")
        cert = self.base / "server.crt"
        subprocess.run(["openssl", "req", "-new", "-x509", "-key", private, "-out", cert, "-days", "1",
                        "-subj", "/CN=localhost", "-addext", "subjectAltName=IP:127.0.0.1"], check=True)
        tls = ssl.create_default_context(ssl.Purpose.CLIENT_AUTH)
        tls.minimum_version = ssl.TLSVersion.TLSv1_2
        tls.load_cert_chain(cert, private)
        seen = set()
        stale = False

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                prefix, folder = self.server.label
                self.send_response_only(200)
                self.end_headers()
                if not self.path.startswith(prefix):
                    return
                seen.add(self.path)
                name = self.path[len(prefix):] or "index.html"
                if name in ("verified", "sso-done"):
                    name += ".html"
                if name in ("call-engine.js", "lucid-crypto.js"):
                    name = "web-common/" + name
                elif not name.startswith("vendor/"):
                    name = folder + "/" + name
                if stale and folder == "web" and name.endswith(".worker.js"):
                    name = "old worker"
                self.wfile.write(name.encode())

        hosts = []
        for label in (("/g/", "guest"), ("/w/", "web")):
            server = HTTPServer(("127.0.0.1", 0), Handler)
            server.label = label
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            worker = threading.Thread(target=server.serve_forever, args=(0.02,))
            worker.start()
            self.addCleanup(server.server_close)
            self.addCleanup(worker.join)
            self.addCleanup(server.shutdown)
            hosts.append(f"127.0.0.1:{server.server_port}")
        files = {name: release.digest(self.pages / name) for name in release.ASSETS}
        release.served_pages(self.pages, files, *hosts, cert)
        self.assertEqual(len(seen), 20)
        stale = True
        with self.assertRaisesRegex(ValueError, r"/w/vendor/livekit/livekit-client.e2ee.worker.js"):
            release.served_pages(self.pages, files, *hosts, cert)


class NativeDrill:
    def test_authenticated_staging_revalidation_and_rollback(self):
        args = self.args
        private, key = self.keys("trusted")
        _, wrong = self.keys("other")
        trust = ["--key", key, "--profile", args.profile]
        store = self.base / "store"
        source = ["--binary", args.binary, "--pages", self.pages]
        sign = ["sign", *trust, *source, "--lock", args.lock, "--revision", args.revision, "--signing-key", private]
        for dll in args.dll:
            sign.extend(["--dll", dll])
        first, second = self.base / "first", self.base / "second"
        approved = release.page_digest(self.pages)
        old = self.cli(*sign, "--out", first, "--pages-sha256", approved)
        check = ["preflight", *trust, "--media", first, "--pin", old]
        self.cli(*check)
        self.cli(*check, *source)
        self.cli(*check, "--binary", args.lock, refused="installer program differs")
        self.cli("preflight", *trust, "--media", first, "--pin", "invalid", refused="approved SHA-256")
        self.cli("preflight", "--key", wrong, "--profile", args.profile, "--media", first, "--pin", old,
                 refused="release refused")
        self.assertFalse(store.exists())
        self.cli(*sign, "--out", first, "--pages-sha256", approved, refused="refusing to overwrite")
        self.cli("verify", "--key", wrong, "--profile", args.profile, "--media", first, "--pin", old, refused="release refused")
        other = "standard" if args.profile == "high" else "high"
        self.cli("verify", "--key", key, "--profile", other, "--media", first, "--pin", old, refused="wrong profile")
        self.cli("stage", *trust, *source, "--media", first, "--pin", old, "--out", store)
        if os.name == "posix":
            self.cli("activate", *trust, "--out", store, "--pin", old)
        (self.pages / "web/web.js").write_bytes(b"new web")
        self.cli(*check, "--pages", self.pages, refused="different browser assets")
        self.cli(*sign, "--out", second, "--pages-sha256", approved, refused="unapproved browser assets")
        self.cli("stage", *trust, *source, "--media", first, "--pin", old, "--out", store, refused="different browser assets")
        new = self.cli(*sign, "--out", second, "--pages-sha256", release.page_digest(self.pages))
        self.cli("verify", *trust, "--media", second, "--pin", old, refused="unapproved release inventory")
        self.cli("stage", *trust, *source, "--media", second, "--pin", new, "--out", store)
        if os.name == "posix":
            link = self.base / release.PROGRAM
            self.cli("activate", *trust, "--out", store, "--pin", new)
            self.assertEqual((link.resolve().parent / "web/web.js").read_bytes(), b"new web")
            self.cli("activate", *trust, "--out", store, "--pin", old)
            self.assertEqual((link.resolve().parent / "web/web.js").read_bytes(), b"web/web.js")
        for name in [release.PROGRAM, "Cargo.lock", "guest/index.html", "vendor/livekit/livekit-client.umd.js",
                     *(path.name for path in args.dll)]:
            path = store / new / name
            data = path.read_bytes()
            path.write_bytes(b"modified")
            self.cli("verify", *trust, "--media", store / new, "--pin", new, refused="digest mismatch")
            path.write_bytes(data)
        manifest = store / new / release.INVENTORY
        info = json.loads(manifest.read_bytes())
        info["system"][next(iter(info["system"]))] = "0" * 64
        manifest.write_bytes(release.canonical(info))
        subprocess.run(["openssl", "dgst", "-sha256", "-sign", private, "-out", store / new / release.SIGNATURE, manifest], check=True)
        # Authentic files can be inspected off target. They still cannot be activated there.
        self.cli("preflight", *trust, "--media", store / new, "--pin", release.digest(manifest))
        self.cli("verify", *trust, "--media", store / new, "--pin", release.digest(manifest), refused="system loader digest mismatch")
        if os.name == "posix":
            self.cli("activate", *trust, "--out", store, "--pin", new, refused="unapproved release inventory")
            self.assertEqual(self.cli("current", *trust, "--out", store), old)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--profile", choices=("standard", "high"), required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--lock", type=Path, default=Path("Cargo.lock"))
    parser.add_argument("--dll", type=Path, action="append", default=[])
    class NativeRelease(NativeDrill, ReleaseTest):
        args = parser.parse_args()
    unittest.main(argv=[sys.argv[0]])
