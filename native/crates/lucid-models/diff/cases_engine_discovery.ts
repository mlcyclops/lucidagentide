// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/engine_discovery.ts: the two parsers, the path helpers, the group lookup and the
// exact bytes of the two written files. Temp paths never reach the fixture.
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  discoveryDir, discoveryPath, nonceDir, noncePath, parseDiscovery, parseNonceRecord, resolveNonceGroup,
  writeDiscovery, writeNonceRecord, type EngineDiscovery,
} from "../../../../desktop/engine_discovery.ts";

const BASE = { v: 1, pid: 4242, port: 5319, nonce: "nonce-a", version: "2.3.0", flavor: "agent", startedAt: "2026-09-28T10:00:00.000Z" };
const FULL = { ...BASE, token: "tok-a" };
const set = (o: object, k: string, v: unknown): string => JSON.stringify({ ...o, [k]: v });
const without = (o: object, k: string): string => JSON.stringify(Object.fromEntries(Object.entries(o).filter(([n]) => n !== k)));

const VALUES: unknown[] = [null, true, 0, 1, -1, 1.5, 5319.5, 65535, 65536, 4294967295, "", " ", "\u00a0", "\ufeff", "\u0085", "x", " x ", "é🦀", [], {}];
const RAWS = [
  "", "not json", "[]", "null", "1", '"s"', "{}", "\ufeff{}",
  JSON.stringify(BASE), JSON.stringify(FULL), JSON.stringify({ ...FULL, extra: 1 }), JSON.stringify({ ...BASE, extra: 1 }),
  `{"v":1.0,"pid":4242.0,"port":5.319e3,"nonce":"n","version":"1","flavor":"a","startedAt":"s","token":"t"}`,
  `{"v":1,"pid":1,"pid":2,"port":3,"nonce":"n","version":"1","flavor":"a","startedAt":"s","token":"t"}`,
  ...Object.keys(FULL).flatMap((k) => [without(BASE, k), without(FULL, k), ...VALUES.flatMap((v) => [set(BASE, k, v), set(FULL, k, v)])]),
];

const GROUPS = "root:x:0:\n#comment\nlucid-discovery:x:998:a,b\nbad:x:12a:\nshort:x\nempty:x::\nlucid-discovery:x:7:\ncrlf:x:5\r\nlast:x:4000";
const SPECS = [null, "", "  ", "0", "1234", " 42 ", "4294967295", "root", "lucid-discovery", "  lucid-discovery\t", "bad", "short", "empty", "crlf", "last", "nope", "-1", "1.5", "#comment"];

const ENVS: Record<string, string>[] = [
  { LUCID_DATA_ROOT: "/tmp/ud" },
  { LUCID_DATA_ROOT: "/tmp/ud", LUCID_DISCOVERY_NONCE_DIR: "/run/n" },
  { LUCID_DATA_ROOT: "/tmp/ud", LUCID_DISCOVERY_NONCE_DIR: "" },
  { LUCID_DATA_ROOT: " " },
];

const WRITES: EngineDiscovery[] = [
  { v: 1, pid: 4242, port: 5319, nonce: "nonce-a", version: "2.3.0", flavor: "agent", startedAt: "2026-09-28T10:00:00.000Z", token: "tok-a" },
  { v: 1, pid: 1, port: 65535, nonce: 'q"\\/\b\f\n\r\t\u0001\u007f\u2028é🦀', version: "v", flavor: "f", startedAt: "s", token: "</script>" },
];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const dir = mkdtempSync(join(tmpdir(), "lucid-diff-disc-"));
  try {
    const groups = join(dir, "group");
    writeFileSync(groups, GROUPS);
    const resolve = (spec: string | null) => {
      try { return { gid: resolveNonceGroup(spec ?? undefined, groups) }; }
      catch (e) { return { error: (e as Error).message.replace(groups, "<groupFile>") }; }
    };
    const written = (d: EngineDiscovery) => {
      const token = join(dir, "t.json");
      const nonce = join(dir, "n.json");
      writeDiscovery(token, d);
      writeNonceRecord(nonce, d, null);
      return { token: readFileSync(token, "utf8"), nonce: readFileSync(nonce, "utf8") };
    };
    return {
      parse_discovery: RAWS.map((raw) => ({ in: raw, out: parseDiscovery(raw) })),
      parse_nonce_record: RAWS.map((raw) => ({ in: raw, out: parseNonceRecord(raw) })),
      resolve_nonce_group: SPECS.map((spec) => ({ in: { spec, groups: GROUPS }, out: resolve(spec) })),
      dirs: ENVS.map((env) => ({
        in: env,
        out: {
          discoveryDir: discoveryDir(env), nonceDir: nonceDir(env),
          discoveryPath: discoveryPath(discoveryDir(env), 5319), noncePath: noncePath(nonceDir(env), 5320),
        },
      })),
      written: WRITES.map((d) => ({ in: d, out: written(d) })),
    };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}
