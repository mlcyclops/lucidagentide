# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""NDJSON server contract (ADR-0002). Tests the pure request handler.

The server NEVER decides "safe": it returns findings or an error. Malformed
input yields an error object (which the TS gate maps to BLOCK) -- the loop must
not crash on a bad line.
"""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from server import SCANNER_VERSION, _handle  # noqa: E402


def test_clean_request_well_formed_response():
    resp = _handle('{"id": "r1", "text": "hello world"}')
    assert resp["id"] == "r1"
    assert resp["findings"] == []
    assert resp["scanner_version"] == SCANNER_VERSION


def test_poisoned_request_reports_finding():
    text = "edit" + chr(0x200B) + "file"
    import json

    resp = _handle(json.dumps({"id": "r2", "text": text}))
    assert resp["id"] == "r2"
    assert any(f["type"] == "zero-width" for f in resp["findings"])


def test_invalid_json_is_error_not_crash():
    resp = _handle("{not json")
    assert "error" in resp
    assert resp["id"] is None


def test_missing_id_is_error():
    resp = _handle('{"text": "hi"}')
    assert "error" in resp


def test_missing_text_is_error_but_keeps_id():
    resp = _handle('{"id": "r3"}')
    assert resp["id"] == "r3"
    assert "error" in resp


def test_scanner_exception_is_error_reply_not_crash(monkeypatch):
    """P-SCANLIVE.1: a scanner exception answers that request with an error; the loop survives."""
    import server

    def boom(_text):
        raise RuntimeError("scanner bug")

    monkeypatch.setattr(server, "inspect_text", boom)
    resp = _handle('{"id": "r4", "text": "hello"}')
    assert resp["id"] == "r4"
    assert "error" in resp
    assert "findings" not in resp


def test_nesting_has_a_fixed_limit():
    """The same on every Python version. Brackets inside a string do not nest."""
    import json

    from server import MAX_DEPTH

    def ask(depth):  # the request object is one level itself
        return _handle('{"id": "n", "text": "x", "policy": ' + "[" * (depth - 1) + "]" * (depth - 1) + "}")

    assert ask(MAX_DEPTH)["findings"] == []
    for depth in (MAX_DEPTH + 1, 100_000):
        resp = ask(depth)
        assert resp["id"] is None and resp["error"].startswith("invalid-json: ")
    text = '[{"\\' * 1000 + chr(0x200B)
    for ascii_only in (True, False):
        resp = _handle(json.dumps({"id": "t", "text": text}, ensure_ascii=ascii_only))
        assert [f["index"] for f in resp["findings"]] == [len(text) - 1]
