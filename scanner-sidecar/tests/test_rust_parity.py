# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""The Rust scanner (native/lucid-scanner, ADR-R008) against this one, reply for reply.

Python is the reference: every reply of the Rust program must be the same bytes this server writes.

    cargo build --release --manifest-path native/lucid-scanner/Cargo.toml
    uv run --no-project --python 3.12 --with pytest python -m pytest scanner-sidecar -s

LUCID_SCANNER_BIN     the program to test (then a missing one fails instead of skipping)
LUCID_PARITY_TEXTS    random texts to compare (default 1,000,000)
LUCID_PARITY_SEED     their seed (printed on every run)
"""

import json
import os
import random
import subprocess
import sys
import threading
import unicodedata
from pathlib import Path

import pytest

SIDECAR = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SIDECAR))

import gen_rust  # noqa: E402
from fixtures.adversarial import CLEAN_CORPUS, FIXTURES  # noqa: E402
from server import _handle  # noqa: E402

if unicodedata.unidata_version != gen_rust.UNICODE_VERSION:
    _why = f"this Python has Unicode {unicodedata.unidata_version}, the Rust scanner {gen_rust.UNICODE_VERSION}"
    if os.environ.get("LUCID_SCANNER_BIN"):
        pytest.fail(_why, pytrace=False)
    pytest.skip(_why, allow_module_level=True)

_EXE = "lucid-scanner.exe" if os.name == "nt" else "lucid-scanner"
BIN = Path(os.environ.get("LUCID_SCANNER_BIN") or gen_rust.CRATE / "target" / "release" / _EXE)


@pytest.fixture(scope="module")
def binary() -> str:
    if not BIN.is_file():
        if os.environ.get("LUCID_SCANNER_BIN"):
            pytest.fail(f"LUCID_SCANNER_BIN names no file: {BIN}")
        pytest.skip(f"not built: {BIN}")
    return str(BIN)


def test_the_committed_rust_files_are_current():
    assert gen_rust.TABLES.read_text(encoding="utf-8") == gen_rust.tables(), "run scanner-sidecar/gen_rust.py"
    assert gen_rust.GOLDEN.read_text(encoding="utf-8") == gen_rust.golden(), "run scanner-sidecar/gen_rust.py"


class Rust:
    """One Rust scanner process, asked a batch of lines at a time."""

    def __init__(self, path: str):
        self.proc = subprocess.Popen([path], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def __enter__(self) -> "Rust":
        return self

    def __exit__(self, *_exc) -> None:
        self.proc.kill()
        self.proc.wait()

    def compare(self, lines: list[str]) -> None:
        payload = "".join(line + "\n" for line in lines).encode("utf-8")

        def feed():
            self.proc.stdin.write(payload)
            self.proc.stdin.flush()

        writer = threading.Thread(target=feed)
        writer.start()
        for line in lines:
            got = self.proc.stdout.readline().decode("ascii").rstrip("\n")
            want = json.dumps(_handle(line), ensure_ascii=True)
            assert got == want, f"request: {line[:2000]!a}\npython: {want[:2000]}\nrust:   {got[:2000]}"
        writer.join()


def _request(i: int, text: str, raw: bool = False) -> str:
    return json.dumps({"id": f"s{i}", "text": text, "policy": {}}, ensure_ascii=not raw)


def test_fixtures_and_clean_texts(binary):
    with Rust(binary) as rust:
        rust.compare([_request(i, f["text"], raw) for i, f in enumerate(FIXTURES) for raw in (False, True)])
        rust.compare([_request(i, t, raw) for i, t in enumerate(CLEAN_CORPUS) for raw in (False, True)])
    for text in CLEAN_CORPUS:
        assert _handle(_request(0, text))["findings"] == []


def test_the_same_bytes_get_the_same_replies_from_both_processes(binary):
    """Line splitting and decoding, which `_handle` alone does not cover."""
    ok = '{"id": "a", "text": "x\u200b"}'
    data = f'{ok}\r\n\r\n{ok}\r{ok}\n\n\ufeff{ok}\n {ok} \n{{"id":"l","text":"a\u2028b\x7f"}}'.encode("utf-8")

    def replies(cmd: list[str], cwd: Path) -> list[bytes]:
        out = subprocess.run(cmd, cwd=cwd, input=data, capture_output=True, check=True, timeout=60).stdout
        # The words after "invalid-json: " are each parser's own.
        return [line.split(b'"invalid-json: ')[0] for line in out.splitlines()]

    env_python = [sys.executable, "-B", "server.py"]
    assert replies([binary], SIDECAR) == replies(env_python, SIDECAR)


def test_every_code_point(binary):
    """Each code point alone, after a Cyrillic look-alike, and between Latin and that look-alike:
    together they show its category, its name, whether it joins a word and whether it counts as Latin."""
    step = 512
    lines = []
    for start in range(0, sys.maxunicode + 1, step):
        probes = []
        for cp in range(start, start + step):
            c = chr(cp)
            probes += [c, "\u0430" + c, "a" + c + "\u0430"]
        lines.append(_request(start, " ".join(probes)))
    assert len(lines) * step == sys.maxunicode + 1
    with Rust(binary) as rust:
        for i in range(0, len(lines), 128):
            rust.compare(lines[i : i + 128])


_RISKY = (
    [chr(c) for c in (0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF, 0x180E)]
    + [chr(c) for c in (0x202A, 0x202B, 0x202C, 0x202D, 0x202E, 0x2066, 0x2067, 0x2068, 0x2069, 0x200E, 0x061C)]
    + [chr(c) for c in (0xE0000, 0xE0001, 0xE0020, 0xE0041, 0xE007F, 0xE0080, 0x00AD, 0x070F, 0x1D173, 0x110BD)]
    + [chr(c) for c in (0xDFFF, 0xD800, 0xDBFF, 0xDC00, 0xE000, 0xF8FF, 0xF900, 0xF0000, 0xFFFFD, 0x10FFFD, 0x10FFFF)]
    + [chr(c) for c in sorted(gen_rust.scanner._LATIN_CONFUSABLE)]
    # Greek and Cyrillic that look like nothing Latin, marks, other scripts, letters added after 15.0.
    + list("\u0394\u03a3\u03bb\u03bc\u03c0\u0431\u0434\u0436\u0301\u0308\u20dd\ufe0f\u05d0\u0627\u4e2d\uac00")
    + [chr(c) for c in (0xFF41, 0x1D400, 0x2090, 0xAA, 0x212B, 0x1C89, 0xA7CB, 0x10D40, 0x0378, 0x1F389, 0x20BB7)]
)
_NORMAL = list("abcdefghijklmnopqrstuvwxyzABCXYZ0123456789_-.,:;/()'\"\\ \t\n\r\u00e9\u00fc") + ["\x00", "\x1f", "\x7f"]


def _random_text(rng: random.Random) -> str:
    out = []
    for _ in range(rng.randrange(25)):
        pick = rng.random()
        if pick < 0.55:
            out.append(rng.choice(_NORMAL))
        elif pick < 0.96:
            out.append(rng.choice(_RISKY))
        else:
            out.append(chr(rng.randrange(sys.maxunicode + 1)))
    return "".join(out)


def test_random_texts(binary, capsys):
    total = int(os.environ.get("LUCID_PARITY_TEXTS", "1000000"))
    seed = int(os.environ.get("LUCID_PARITY_SEED") or random.SystemRandom().randrange(2**63))
    with capsys.disabled():
        print(f"\nLUCID_PARITY_SEED={seed} LUCID_PARITY_TEXTS={total}")
    rng = random.Random(seed)
    with Rust(binary) as rust:
        for start in range(0, total, 5000):
            lines = []
            for i in range(start, min(start + 5000, total)):
                text = _random_text(rng)
                # Half as raw UTF-8, where the text allows it, as the TypeScript client writes it.
                raw = rng.random() < 0.5 and not any("\ud800" <= c <= "\udfff" for c in text)
                lines.append(_request(i, text, raw))
            rust.compare(lines)
