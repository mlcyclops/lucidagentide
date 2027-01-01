# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""Write what native/lucid-scanner takes from the Python scanner (ADR-R008).

    native/lucid-scanner/src/tables.rs   Unicode data and the scanner's character sets
    native/lucid-scanner/tests/golden.tsv  request lines and the exact replies Python gives

The Rust program carries one fixed Unicode version, the one of the CPython the app bundles.
Run with that interpreter after any change to scanner.py, server.py or the fixtures:

    uv run --no-project --python 3.12 scanner-sidecar/gen_rust.py

tests/test_rust_parity.py fails when a committed file differs from what this writes.
"""

from __future__ import annotations

import json
import sys
import unicodedata
from pathlib import Path

import scanner
from fixtures.adversarial import CLEAN_CORPUS, FIXTURES
from server import MAX_DEPTH, _handle

UNICODE_VERSION = "15.0.0"
CRATE = Path(__file__).resolve().parent.parent / "native" / "lucid-scanner"
TABLES = CRATE / "src" / "tables.rs"
GOLDEN = CRATE / "tests" / "golden.tsv"

_HEADER = "// Copyright (c) 2026 TechLead 187 LLC\n// SPDX-License-Identifier: BUSL-1.1\n"


def _ranges(cps: list[int]) -> list[tuple[int, int]]:
    out: list[tuple[int, int]] = []
    for cp in cps:
        if out and out[-1][1] + 1 == cp:
            out[-1] = (out[-1][0], cp)
        else:
            out.append((cp, cp))
    return out


def _range_table(name: str, doc: str, cps: list[int]) -> str:
    rows = "".join(f"    (0x{a:04X}, 0x{b:04X}),\n" for a, b in _ranges(cps))
    return f"\n/// {doc}\npub(crate) const {name}: &[(u32, u32)] = &[\n{rows}];\n"


def _list(name: str, doc: str, cps: list[int]) -> str:
    rows = "".join(f"    0x{cp:04X},\n" for cp in cps)
    return f"\n/// {doc}\npub(crate) const {name}: &[u32] = &[\n{rows}];\n"


def tables() -> str:
    """The text of tables.rs."""
    every = range(sys.maxunicode + 1)
    cf = [c for c in every if unicodedata.category(chr(c)) == "Cf"]
    word = [c for c in every if unicodedata.category(chr(c))[0] in "LM"]
    latin = [c for c in every if scanner._script_of(chr(c)) == "LATIN"]
    bidi = [c for c in every if unicodedata.name(chr(c), "") in scanner.BIDI_NAMES]
    zero_width = sorted(scanner.ZERO_WIDTH)
    confusable = sorted(scanner._LATIN_CONFUSABLE)
    # The Rust pass flags a confusable without looking up its script: that only matches Python
    # while every one of them is a letter of a homoglyph-prone script.
    for c in confusable:
        assert scanner._script_of(chr(c)) in scanner._HOMOGLYPH_PRONE, hex(c)
    # Names of everything that can appear in a finding. Private use has none.
    reportable = sorted({*cf, *range(0xE0000, 0xE0080), *zero_width, *bidi, *confusable})
    names = [(c, unicodedata.name(chr(c))) for c in reportable if unicodedata.name(chr(c), "")]
    name_rows = "".join(f'    (0x{c:04X}, "{n}"),\n' for c, n in names)
    return (
        _HEADER
        + "\n// Written by scanner-sidecar/gen_rust.py. Do not edit.\n"
        + "\n/// The Unicode version of every table here.\n"
        + f'pub(crate) const UNICODE_VERSION: &str = "{unicodedata.unidata_version}";\n'
        + "\n/// `SCANNER_VERSION` of scanner.py.\n"
        + f'pub(crate) const SCANNER_VERSION: &str = "{scanner.SCANNER_VERSION}";\n'
        + "\n/// `MAX_DEPTH` of server.py.\n"
        + f"pub(crate) const MAX_DEPTH: usize = {MAX_DEPTH};\n"
        + _range_table("FORMAT", "General category Cf.", cf)
        + _range_table("WORD", "General categories L and M: what a token is made of.", word)
        + _range_table("LATIN", "Letters whose name starts with LATIN.", latin)
        + _list("ZERO_WIDTH", "`ZERO_WIDTH` of scanner.py.", zero_width)
        + _list("BIDI", "The characters named in `BIDI_NAMES` of scanner.py.", bidi)
        + _list("CONFUSABLE", "`_LATIN_CONFUSABLE` of scanner.py.", confusable)
        + "\n/// Names of the characters a finding can carry, sorted by code point.\n"
        + f"pub(crate) const NAMES: &[(u32, &str)] = &[\n{name_rows}];\n"
    )


def _golden_requests() -> list[str]:
    """Request lines, ASCII only (no invisible character is ever committed)."""
    texts = [f["text"] for f in FIXTURES] + list(CLEAN_CORPUS)
    texts += [
        "\U0001f389\u200b\U000e0041\U0001d400\u0430a",  # offsets after characters outside the BMP
        "a\ud800\u200b\udc00b",  # lone surrogates are one character each
        "\ue000\U000f0000\U0010fffd\uf8ff",
        "\U000e0000\U000e0002\U000e007f\u00ad\u061c\u070f\U0001d173",
        "\u0430\u0301a \u0430_a \u0430-a \u0394v \u0394\u0430v",
    ]
    lines = [json.dumps({"id": f"g{i}", "text": t, "policy": {}}) for i, t in enumerate(texts)]
    lines += [
        '{"id": "no-policy", "text": "a\\u200Bb"}',
        '  {"id":"spaces","text":"x"}  ',
        '{"text": "x", "id": "order", "extra": [1.5e+3, -0, true, false, null, NaN, Infinity, -Infinity, {}, []]}',
        '{"id": "dup", "id": "dup2", "text": "x", "text": "\\u200b"}',
        '{"id": "dup3", "text": "x", "text": 4}',
        '{"id": "dup4", "text": "x", "id": null}',
        '{"\\u0069d": "escaped-key", "te\\u0078t": "\\ud83c\\udf89\\u200b"}',
        '{"id": "\\ud800\\u00e9\\u0001\\"\\\\\\/\\b\\f\\n\\r\\t\\u007f", "text": ""}',
        '{"id": "high-then-pair", "text": "\\ud800\\ud83c\\udf89\\u200b"}',
        '[1, 2]',
        '"text"',
        "5",
        "null",
        "{}",
        '{"text": "hi"}',
        '{"id": 1, "text": "hi"}',
        '{"id": "r3"}',
        '{"id": "r4", "text": ["x"]}',
        "{not json",
        " ",
        '{"id": "a", "text": "x"} x',
        '{"id": "a", "text": "x",}',
        '{"id": "a", "text": "\\x"}',
        '{"id": "a", "text": "\\u12"}',
        '{"id": "a", "text": "\\ud800\\uzzzz"}',
        '{"id": "a", "text": "x", "n": 01}',
        '{"id": "a", "text": "x", "n": 1.}',
        '{"id": "a", "text": "x", "n": ' + "1" * 4301 + "}",
        '{"id": "long-float", "text": "x", "n": ' + "1" * 4301 + ".0}",
        *(
            '{"id": "%s", "text": "x", "policy": %s}' % (name, value)
            for name, value in (
                # The request object is one of the MAX_DEPTH.
                ("deepest", "[" * (MAX_DEPTH - 1) + "]" * (MAX_DEPTH - 1)),
                ("too-deep", "[" * MAX_DEPTH + "]" * MAX_DEPTH),
                ("deepest-objects", '{"k": ' * (MAX_DEPTH - 1) + "0" + "}" * (MAX_DEPTH - 1)),
                ("too-deep-objects", '{"k": ' * MAX_DEPTH + "0" + "}" * MAX_DEPTH),
                ("wide", "[" + ", ".join(["[]", "{}"] * MAX_DEPTH) + "]"),
                ("in-a-string", '"' + "[{" * MAX_DEPTH + '\\\\\\"' + "[{" * MAX_DEPTH + '\\\\"'),
            )
        ),
        "[" * MAX_DEPTH + "]" * MAX_DEPTH,
        "[" * (MAX_DEPTH + 1) + "]" * (MAX_DEPTH + 1),
    ]
    return lines


def golden() -> str:
    """The text of golden.tsv: `request<TAB>reply`, one pair per line."""
    rows = []
    for line in _golden_requests():
        assert "\t" not in line and "\n" not in line and "\r" not in line, line
        rows.append(f"{line}\t{json.dumps(_handle(line), ensure_ascii=True)}\n")
    return "".join(rows)


def main() -> int:
    if unicodedata.unidata_version != UNICODE_VERSION:
        print(
            f"need Unicode {UNICODE_VERSION} (CPython 3.12), this interpreter has {unicodedata.unidata_version}",
            file=sys.stderr,
        )
        return 1
    for path, body in ((TABLES, tables()), (GOLDEN, golden())):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8", newline="\n")
        print(path)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
