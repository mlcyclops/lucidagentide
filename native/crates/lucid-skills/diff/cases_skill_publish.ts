// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/skill_publish.ts: publish an artifact into an empty registry, then load it
// back. Resource paths that do not name a file under `res` are not in here: the Rust port leaves them out.
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { buildSkillArtifact, loadFromLocalRegistry, LocalRegistryPublisher } from "../../../../desktop/skill_publish.ts";

interface Input { name: string; version: string; content: string; resources: { path: string; content: string }[]; signed: boolean }

const skill = (name: string, version: string, extra: Partial<Input> = {}): Input => ({ name, version, content: "# s\n\nbody", resources: [], signed: false, ...extra });

const INPUTS: Input[] = [
  skill("a", "1"), skill("incident-triage", "1.2.0", { signed: true }), skill("a1-b2", "v_2.0-rc.1"), skill("t", "1", { content: "" }),
  skill("t", "1", { content: "q\"\\\n\u0001\u007f\u2028é🦀" }),
  skill("t", "1", { resources: [{ path: "scripts/run.sh", content: "echo hi" }, { path: "refs/é🦀.md", content: "n" }, { path: "a//b/./c", content: "d" }] }),
  skill("t", "1", { resources: [{ path: "", content: "x" }, { path: "x/../y", content: "z" }] }),
  skill("t", "1", { resources: [{ path: "/abs", content: "x" }, { path: "q\"uote", content: "\ttab" }] }),
  skill("Not A Slug", "1.0.0"), skill("", "1"), skill("a--b", "1"), skill("-a", "1"), skill("a-", "1"), skill("A", "1"), skill("a_b", "1"), skill("é", "1"),
  skill("ok", ""), skill("ok", ".."), skill("ok", ".1"), skill("ok", "-1"), skill("ok", "1/2"), skill("ok", "1é"), skill("ok", "1 "), skill("ok", "1\n"), skill("ok", "1..2"),
];

export async function skillPublishCases(): Promise<{ in: Input; out: unknown }[]> {
  const cases: { in: Input; out: unknown }[] = [];
  for (const i of INPUTS) {
    const root = mkdtempSync(join(tmpdir(), "lucid-pub-diff-"));
    try {
      const sign = i.signed ? (c: string) => ({ signature: `sig-${c.length}`, keyId: "k1" }) : undefined;
      const artifact = buildSkillArtifact(i, sign);
      const { location, ...receipt } = await new LocalRegistryPublisher(root).publish(artifact);
      const manifest = receipt.ok
        ? readFileSync(join(location!, "artifact.json"), "utf8").replace(/"publishedAt": "[^"]*"/, '"publishedAt": "T"')
        : null;
      const loaded = receipt.ok ? loadFromLocalRegistry(i.name, undefined, root) : null;
      cases.push({ in: i, out: { digest: artifact.digest, receipt, manifest, loaded } });
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  }
  return cases;
}
