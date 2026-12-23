// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/env_file.ts (fake values only). gen.ts calls the default export with its `add`.

import { blankDotEnv, guessKind, mapEnvName, parseDotEnv } from "../../../../desktop/env_file.ts";
import type { Add } from "./gen.ts";

// Deterministic pseudo-random documents built from the characters the parser treats specially.
const ATOMS = [
  "A", "B", "_", "1", "export", " ", " ", "\t", "=", "=", "\"", "\"", "'", "`", "\\", "#", "$", "n", "r", "t", "x",
  "\n", "\n", "\n", "\r\n", "\r", "\u2028", "\u00a0", "\u0085", "\ufeff", "\u00e9", "\ud83d\ude00",
];
function documents(count: number): string[] {
  let seed = 7;
  const next = (n: number): number => {
    seed = (seed * 48271) % 2147483647;
    return seed % n;
  };
  return Array.from({ length: count }, () => {
    let out = "";
    const length = next(60);
    for (let i = 0; i < length; i++) out += ATOMS[next(ATOMS.length)];
    return out;
  });
}

export default function envFileCases(add: Add): void {
  const fixed = [
    "", "\n", "\ufeff", "\ufeff\ufeffA=1", "A=1", "A=1\n", "A=1\r\n", "A=1\r", "export A=1", "export=1", "export =1", "export export=1", "exportA=1",
    "  export\t\tA =  v  ", "A==b", "A= =b", "A=#x", "A= #x", "A=a #b #c", "A=#a #b", "A=a#b", "A=\"\"", "A=''", "A=``", "A=\"a\" # c", "A=\"a\"#c",
    "A=\"a\" c", "A='a\\'", "A=\"a\\\"", "A=\"a\\\"b\"", "A=\"\\n\\r\\t\\\"\\\\\\$\\`\\'\\q\"", "A=\"x\\\ny\"", "A=\"l1\nl2\nl3\"\nB=2",
    "A=\"never\nB=1\nC=2", "A='1\n2' junk\nB=3", "1A=x\nnot a line\n=x\nA B=1", "# only\n   # indented\n\n \t ", "A=1\nA=2\nB=3\nA=4",
    "__proto__=1\nconstructor=2\ntoString=3", "  A=\"x\n y\"  # c\nB=1", "A=\u2028x", "A=\r x", "\u00a0# c\n\u00a0A=1",
  ];
  [...fixed, ...documents(300)].forEach((text, i) => {
    add("parse_dot_env", `${i}`, text, (t) => {
      const p = parseDotEnv(t);
      return { assignments: p.assignments, entries: p.entries, problems: p.problems };
    });
    add("blank_dot_env", `${i}/all`, { text, names: null as string[] | null }, (v) => blankDotEnv(v.text));
    add("blank_dot_env", `${i}/some`, { text, names: ["A", "_"] as string[] | null }, (v) => blankDotEnv(v.text, new Set(v.names!)));
  });

  const names = [
    "A", "_", "PAT", "MY_PAT", "XPAT", "pat", "APIKEY", "API_KEY", "X_KEY", "KEY", "SECRET_KEY", "ACCESS_KEY", "MONKEY", "TOKEN", "BEARER", "A_bearer",
    "PASSWORD", "PASSWD", "PASS", "PWD", "PORT", "pa\u017fsword", "PATH", "GITHUB_TOKEN", "GH_TOKEN", "GITLAB_TOKEN", "AZURE_DEVOPS_EXT_PAT",
    "github_token", "OPENAI_API_KEY", "A".repeat(200), "", "1A", "A-B", "A B", "A\n", "\u00e9",
  ];
  const values = [
    "v", "", "-----BEGIN PRIVATE KEY-----\nx", "  -----BEGIN A-----  ", "-----BEGIN -----", "-----BEGIN key-----", "-----BEGIN X----", "x -----BEGIN A-----",
    "eyJa.b.c", "eyJa.b.", "eyJa..c", "eyJ.b.c", "eyJa.b", "eyJa.b.c.d", "eyJa.b.c\n", " eyJa.b.c",
  ];
  names.forEach((name, i) => add("guess_kind", `name/${i}`, { name, value: "v" }, (v) => guessKind(v.name, v.value)));
  values.forEach((value, i) => add("guess_kind", `value/${i}`, { name: "MY_TOKEN", value }, (v) => guessKind(v.name, v.value)));
  names.forEach((name, i) => add("map_env_name", `${i}`, { name, value: "v" }, (v) => {
    try {
      return mapEnvName(v.name, v.value, new Set(["OPENAI_API_KEY", "PATH"]), (n) => `ws:0123456789abcdef:${n}`);
    } catch (e) {
      return { error: (e as Error).message };
    }
  }));
}
