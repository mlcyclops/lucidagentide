# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

"""Write the Unicode data of both scanners (ADR-R008).

    scanner-sidecar/unicode_data.py        what a Python with an older Unicode version is missing
    native/lucid-scanner/src/tables.rs     Unicode data and the scanner's character sets
    native/lucid-scanner/tests/golden.tsv  request lines and the exact replies Python gives

The data comes from UnicodeData.txt of unicode.org, checked against SOURCES. Run with a CPython that has the
newest version there, after any change to scanner.py, server.py or the fixtures:

    uv run --no-project --python 3.15 scanner-sidecar/gen_rust.py

tests/test_rust_parity.py computes the same files from that CPython's own data and compares.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
import sys
import unicodedata
import urllib.request
from collections.abc import Callable
from pathlib import Path

import scanner
from fixtures.adversarial import CLEAN_CORPUS, FIXTURES
from server import MAX_DEPTH, _handle

# SHA-256 of https://www.unicode.org/Public/<version>/ucd/UnicodeData.txt. The last is the version both
# scanners use. The others are those of CPython 3.11 to 3.14, on which a source checkout may run.
SOURCES = {
    "14.0.0": "36018e68657fdcb3485f636630ffe8c8532e01c977703d2803f5b89d6c5feafb",
    "15.0.0": "806e9aed65037197f1ec85e12be6e8cd870fc5608b4de0fffd990f689f376a73",
    "15.1.0": "2fc713e6a31a87c4850a37fe2caffa4218180fadb5de86b43a143ddb4581fb86",
    "16.0.0": "ff58e5823bd095166564a006e47d111130813dcf8bf234ef79fa51a870edb48f",
    "17.0.0": "2e1efc1dcb59c575eedf5ccae60f95229f706ee6d031835247d843c11d96470c",
}
*OLDER, UNICODE_VERSION = SOURCES
SIDECAR = Path(__file__).resolve().parent
CRATE = SIDECAR.parent / "native" / "lucid-scanner"
PYTHON_DATA = SIDECAR / "unicode_data.py"
TABLES = CRATE / "src" / "tables.rs"
GOLDEN = CRATE / "tests" / "golden.tsv"

_HEADER = "// Copyright (c) 2026 TechLead 187 LLC\n// SPDX-License-Identifier: BUSL-1.1\n"
_DATA_LICENSE = "Unicode data files: (c) Unicode, Inc., Unicode License v3, https://www.unicode.org/license.txt"


class Ucd:
    """General categories and names of one Unicode version."""

    def __init__(self, category: Callable[[int], str], name: Callable[[int], str]):
        self.category = category
        self.name = name

    @classmethod
    def of_this_python(cls) -> Ucd:
        return cls(lambda c: unicodedata.category(chr(c)), lambda c: unicodedata.name(chr(c), ""))

    @classmethod
    def from_unicode_org(cls, version: str) -> Ucd:
        url = f"https://www.unicode.org/Public/{version}/ucd/UnicodeData.txt"
        with urllib.request.urlopen(url, timeout=60) as reply:  # noqa: S310 - a fixed https address
            data = reply.read()
        if hashlib.sha256(data).hexdigest() != SOURCES[version]:
            raise SystemExit(f"{url} does not have the SHA-256 in SOURCES")
        categories: dict[int, str] = {}
        names: dict[int, str] = {}
        first = 0
        for line in data.decode("ascii").splitlines():
            code, name, category = line.split(";")[:3]
            cp = int(code, 16)
            if name.endswith(", First>"):
                first = cp
            elif name.endswith(", Last>"):
                categories.update(dict.fromkeys(range(first, cp + 1), category))
            else:
                categories[cp] = category
                # "<control>" is no name, and Python has none for these either.
                if not name.startswith("<"):
                    names[cp] = name
        return cls(lambda c: categories.get(c, "Cn"), lambda c: names.get(c, ""))

    def seen(self, c: int) -> tuple[str, str]:
        """All that scanner.py takes from the Unicode data of `c`: its class and, where it is read, its name."""
        category, name = self.category(c), self.name(c)
        kind = category[0] if category[0] in "LM" else "Cf" if category == "Cf" else ""
        reads_name = scanner._classify(c, name, category) or (kind == "L" and name.split(" ", 1)[0] == "LATIN")
        return kind, name if reads_name else ""


def python_data(new: Ucd, older: list[Ucd]) -> str:
    """The text of unicode_data.py."""
    changed = {}
    for c in range(sys.maxunicode + 1):
        want = new.seen(c)
        if any(old.seen(c) != want for old in older):
            # A character that stopped being one of these would need more than a table of additions.
            assert want[0], hex(c)
            changed[c] = want
    rows, names = "", ""
    for kind in ("Cf", "L", "M"):
        for a, b in _ranges([c for c, (k, _) in changed.items() if k == kind]):
            rows += f'    (0x{a:04X}, 0x{b:04X}, "{kind}"),\n'
    for c, (_, name) in changed.items():
        if name:
            names += f'    0x{c:04X}: "{name}",\n'
    sources = "".join(f"#   {v}  {digest}\n" for v, digest in SOURCES.items())
    return (
        _HEADER.replace("//", "#")
        + "\n# Written by gen_rust.py. Do not edit.\n"
        + "#\n# From https://www.unicode.org/Public/<version>/ucd/UnicodeData.txt, by SHA-256:\n"
        + sources
        + f"# {_DATA_LICENSE}\n"
        + "\n# The Unicode version of both scanners.\n"
        + f'UNICODE_VERSION = "{UNICODE_VERSION}"\n'
        + "\n# Older versions that become UNICODE_VERSION with ASSIGNED and NAMES, for all the scanner reads.\n"
        + f"OLDER = {json.dumps(OLDER).replace('[', '(').replace(']', ')')}\n"
        + "\n# Letters (L), marks (M) and format characters (Cf) that an older version does not have.\n"
        + f"ASSIGNED = (\n{rows})\n"
        + "\n# The names the scanner reads of them.\n"
        + f"NAMES = {{\n{names}}}\n"
    )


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


def tables(ucd: Ucd) -> str:
    """The text of tables.rs."""
    every = range(sys.maxunicode + 1)
    script = {c: ucd.name(c).split(" ", 1)[0] for c in every if ucd.category(c)[0] == "L"}
    cf = [c for c in every if ucd.category(c) == "Cf"]
    word = [c for c in every if ucd.category(c)[0] in "LM"]
    latin = [c for c, s in script.items() if s == "LATIN"]
    bidi = [c for c in every if ucd.name(c) in scanner.BIDI_NAMES]
    zero_width = sorted(scanner.ZERO_WIDTH)
    confusable = sorted(scanner._LATIN_CONFUSABLE)
    # The Rust pass flags a confusable without looking up its script: that only matches Python
    # while every one of them is a letter of a homoglyph-prone script.
    for c in confusable:
        assert script[c] in scanner._HOMOGLYPH_PRONE, hex(c)
    # Names of everything that can appear in a finding. Private use has none.
    reportable = sorted({*cf, *range(0xE0000, 0xE0080), *zero_width, *bidi, *confusable})
    names = [(c, ucd.name(c)) for c in reportable if ucd.name(c)]
    name_rows = "".join(f'    (0x{c:04X}, "{n}"),\n' for c, n in names)
    return (
        _HEADER
        + "\n// Written by scanner-sidecar/gen_rust.py. Do not edit.\n"
        + f"// From https://www.unicode.org/Public/{UNICODE_VERSION}/ucd/UnicodeData.txt\n"
        + f"// SHA-256 {SOURCES[UNICODE_VERSION]}\n"
        + f"// {_DATA_LICENSE}\n"
        + "\n/// The Unicode version of every table here.\n"
        + f'pub(crate) const UNICODE_VERSION: &str = "{UNICODE_VERSION}";\n'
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
        "\ua7cb\u0430 a\ua7d2\u0430 \U00011f02\u0430 a\U00011f00\u0430 \U0001343f",  # characters newer than 14.0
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


def _write(path: Path, body: str) -> None:
    path.write_text(body, encoding="utf-8", newline="\n")
    print(path)


def main() -> int:
    if unicodedata.unidata_version != UNICODE_VERSION:
        print(f"need a Python with Unicode {UNICODE_VERSION}, this one has {unicodedata.unidata_version}", file=sys.stderr)
        return 1
    if sys.argv[1:] == ["golden"]:
        _write(GOLDEN, golden())
        return 0
    new = Ucd.from_unicode_org(UNICODE_VERSION)
    _write(PYTHON_DATA, python_data(new, [Ucd.from_unicode_org(v) for v in OLDER]))
    _write(TABLES, tables(new))
    # The replies come from the scanner as it is with the file just written.
    return subprocess.run([sys.executable, __file__, "golden"], check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
