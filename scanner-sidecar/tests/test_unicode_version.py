# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""One Unicode version for every scan (ADR-R008), whichever Python runs the scanner.

LUCID_OLDER_PYTHONS=1 fails when a python3.11 to python3.14 is not on PATH, instead of skipping it.
"""

import json
import os
import shutil
import subprocess
import sys
import unicodedata
from pathlib import Path

import pytest

SIDECAR = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(SIDECAR))

import scanner  # noqa: E402
import unicode_data  # noqa: E402
from server import _handle  # noqa: E402

# Every code point in three contexts, and the clean texts. Prints the version, a digest of all findings and
# the findings of the clean texts.
_PROBE = """
import hashlib, json, sys, unicodedata
sys.path.insert(0, ".")
from fixtures.adversarial import CLEAN_CORPUS
from scanner import inspect_text
digest = hashlib.sha256()
for cp in range(sys.maxunicode + 1):
    c = chr(cp)
    digest.update(repr(inspect_text(f"{c} \\u0430{c} a{c}\\u0430")).encode())
print(json.dumps([unicodedata.unidata_version, digest.hexdigest(), [inspect_text(t) for t in CLEAN_CORPUS]]))
"""


def _probe(python: str) -> list:
    out = subprocess.run([python, "-B", "-c", _PROBE], cwd=SIDECAR, capture_output=True, text=True, timeout=300)
    assert out.returncode == 0, out.stderr[-2000:]
    return json.loads(out.stdout)


@pytest.fixture(scope="module")
def reference() -> list:
    return _probe(sys.executable)


def test_this_python_has_the_unicode_version_of_the_scanner():
    assert unicodedata.unidata_version == unicode_data.UNICODE_VERSION, "run the tests with Python 3.15"


def test_the_added_characters_are_what_this_python_says():
    for first, last, kind in unicode_data.ASSIGNED:
        for cp in range(first, last + 1):
            assert unicodedata.category(chr(cp)).startswith(kind), hex(cp)
    for cp, name in unicode_data.NAMES.items():
        assert unicodedata.name(chr(cp)) == name


@pytest.mark.parametrize("minor", [11, 12, 13, 14])
def test_an_older_python_gives_the_same_findings(minor, reference):
    python = shutil.which(f"python3.{minor}")
    if not python:
        assert not os.environ.get("LUCID_OLDER_PYTHONS"), f"no python3.{minor} on PATH"
        pytest.skip(f"no python3.{minor}")
    version, digest, clean = _probe(python)
    assert version in unicode_data.OLDER
    assert (digest, clean) == (reference[1], reference[2])
    assert not any(clean)


def test_a_python_with_another_version_answers_with_what_to_do(monkeypatch):
    category, name = scanner._unicode("99.0.0")
    monkeypatch.setattr(scanner, "_category", category)
    monkeypatch.setattr(scanner, "_name", name)
    # Plain ASCII is refused as well as anything else.
    for text in ("hello", " ", "h\u00e9llo"):
        reply = _handle(json.dumps({"id": "v", "text": text}))
        assert reply["id"] == "v" and "findings" not in reply, text
        for word in ("99.0.0", unicode_data.UNICODE_VERSION, "unset SCANNER_PYTHON", "uv venv"):
            assert word in reply["error"]
