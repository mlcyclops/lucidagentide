// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import * as d from "../../../../../desktop/native_dialog.ts";

const MARKS = [d.PICKED_MARK, d.CANCEL_MARK];
const STDOUTS = [
  "", "\n", "noise", ...MARKS, `${d.PICKED_MARK}C:\\x`, `${d.PICKED_MARK}C:\\x\r\nmore`, `${d.PICKED_MARK}\nC:\\x`, `${d.PICKED_MARK}   `,
  `${d.PICKED_MARK}  /a b  \n`, `${d.PICKED_MARK}a\rb`, `${d.PICKED_MARK}a${d.PICKED_MARK}b`, `${d.PICKED_MARK}a${d.CANCEL_MARK}`,
  `${d.CANCEL_MARK}${d.PICKED_MARK}`, `x${d.CANCEL_MARK}y`, "lucid_picked::x", "LUCID_PICKED:x", `${d.PICKED_MARK}\ufeff\u00a0q\u2028`,
];
const STDERRS = [
  "", "\n\r\n", "  \t ", "boom", "\r\n  first  \r\nsecond", "Definition of new types is not supported in this LANGUAGE MODE.",
  "language\nmode", "e".repeat(158) + "\u{1f600}x", "e".repeat(161), "\u20ac".repeat(200), "\ufeff\n\u00a0x", "a\rb",
];
const TITLES = ["", "Choose a folder", "say \"hi\"", "a \\ b", "\\\"", "My title; rm -rf /", "line\nbreak", "$(x) `y` 'z'", "\u{1f600}"];
const HOMES: (string | null)[] = [null, "", "/home/me", "/h with space", "~"];

export function cases(): unknown {
  const home = process.env.HOME;
  const linux = [];
  for (const title of TITLES) {
    for (const h of HOMES) {
      if (h === null) delete process.env.HOME;
      else process.env.HOME = h;
      linux.push([title, h, d.linuxPickCommands(title)]);
    }
  }
  if (home === undefined) delete process.env.HOME;
  else process.env.HOME = home;
  return {
    marks: MARKS,
    script: d.winPickScript(),
    parse: STDOUTS.map((s) => [s, d.parseWinPick(s)]),
    reason: STDERRS.map((s) => [s, d.winPickFailureReason(s)]),
    mac: TITLES.map((t) => [t, d.escapeAppleScript(t), d.macPickSource(t)]),
    linux,
  };
}
