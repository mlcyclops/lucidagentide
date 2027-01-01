// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/agent/file_store.test.ts — P-AGENT.2b (ADR-0133): workspace-local Agent Spec file persistence.

import { test, expect, describe } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync, mkdirSync, readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { saveSpecFile, loadSpecFile, listSpecFiles, deleteSpecFile, saveSpecTrust, saveImportedSpec, loadSpecTrust, listSpecHistory, loadSpecRevision, SPEC_HISTORY_KEEP, exportDir, shareStem } from "./file_store.ts";
import { newSpecId, SPEC_VERSION, type AgentSpec } from "./spec.ts";

function root(): string {
  return mkdtempSync(join(tmpdir(), "agent-files-"));
}

function spec(name: string, now = 1_700_000_000_000): AgentSpec {
  return {
    spec_id: newSpecId(),
    spec_version: SPEC_VERSION,
    name,
    mode: "built-agent",
    tools: ["web_search"],
    egress: [],
    selfEdit: "individual",
    nodes: [
      { id: "a", kind: "prompt", label: "Plan", prompt: "" },
      { id: "b", kind: "tool", label: "Search", tool: "web_search" },
    ],
    edges: [{ id: "e1", from: "a", to: "b" }],
    created_at: now,
    updated_at: now,
  };
}

describe("agent spec file store (P-AGENT.2b)", () => {
  test("save → load round-trips through .omp/agents/<id>.json", () => {
    const r = root();
    try {
      const s = spec("researcher");
      saveSpecFile(r, s);
      expect(loadSpecFile(r, s.spec_id)).toEqual(s);
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("saving an invalid spec is refused fail-closed (nothing written)", () => {
    const r = root();
    try {
      const bad = { ...spec("bad"), nodes: [] } as unknown as AgentSpec;
      expect(() => saveSpecFile(r, bad)).toThrow(/invalid agent spec/);
      expect(listSpecFiles(r)).toEqual([]);
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("listSpecFiles returns valid specs newest-first and skips corrupted files", () => {
    const r = root();
    try {
      saveSpecFile(r, spec("older", 1000));
      saveSpecFile(r, spec("newer", 2000));
      // drop a corrupted json file in the dir — it must be skipped, not fatal
      mkdirSync(join(r, ".omp", "agents"), { recursive: true });
      writeFileSync(join(r, ".omp", "agents", "junk.json"), "{not json");
      const names = listSpecFiles(r).map((s) => s.name);
      expect(names).toEqual(["newer", "older"]);
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("a corrupted target file loads as null (never a bogus spec)", () => {
    const r = root();
    try {
      const s = spec("corrupt");
      saveSpecFile(r, s);
      writeFileSync(join(r, ".omp", "agents", `${s.spec_id}.json`), "{broken");
      expect(loadSpecFile(r, s.spec_id)).toBeNull();
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("path-traversal ids are refused on save and rejected on load/delete", () => {
    const r = root();
    try {
      expect(() => saveSpecFile(r, { ...spec("evil"), spec_id: "../../etc/passwd" })).toThrow(/invalid spec_id/);
      expect(loadSpecFile(r, "../../secret")).toBeNull();
      expect(deleteSpecFile(r, "../../secret")).toBe(false);
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("deleteSpecFile removes the file and reports it", () => {
    const r = root();
    try {
      const s = spec("todelete");
      saveSpecFile(r, s);
      expect(deleteSpecFile(r, s.spec_id)).toBe(true);
      expect(deleteSpecFile(r, s.spec_id)).toBe(false);
      expect(loadSpecFile(r, s.spec_id)).toBeNull();
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });
});

describe("spec revision history (P-AGENT.17)", () => {
  test("every save snapshots a revision; restore-style load round-trips the exact old spec", () => {
    const r = root();
    try {
      const s1 = spec("v-one", 1000);
      saveSpecFile(r, s1);
      const s2 = { ...s1, name: "v-two", updated_at: 2000 };
      saveSpecFile(r, s2);
      const hist = listSpecHistory(r, s1.spec_id);
      expect(hist.map((h) => h.name)).toEqual(["v-two", "v-one"]); // newest first
      expect(hist[1]).toMatchObject({ updated_at: 1000, nodes: 2, edges: 1 });
      expect(loadSpecRevision(r, s1.spec_id, 1000)).toEqual(s1); // the old revision restores byte-equal
      expect(loadSpecRevision(r, s1.spec_id, 9999)).toBeNull(); // unknown ts → null, never a guess
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test(`history prunes to the newest ${SPEC_HISTORY_KEEP}; re-saving the same revision doesn't multiply`, () => {
    const r = root();
    try {
      const s = spec("pruner", 1);
      for (let i = 1; i <= SPEC_HISTORY_KEEP + 5; i++) saveSpecFile(r, { ...s, updated_at: i * 100 });
      const hist = listSpecHistory(r, s.spec_id);
      expect(hist).toHaveLength(SPEC_HISTORY_KEEP);
      expect(hist[0]!.updated_at).toBe((SPEC_HISTORY_KEEP + 5) * 100); // newest kept
      expect(hist.at(-1)!.updated_at).toBe(600); // oldest five pruned
      saveSpecFile(r, { ...s, updated_at: (SPEC_HISTORY_KEEP + 5) * 100 }); // identical re-save
      expect(listSpecHistory(r, s.spec_id)).toHaveLength(SPEC_HISTORY_KEEP);
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });
});

describe("spec trust sidecar (P-AGENT.9)", () => {
  test("save → load round-trips a trust record; missing sidecar defaults to trusted (local author)", () => {
    const r = root();
    try {
      const s = spec("imported");
      saveSpecFile(r, s);
      expect(loadSpecTrust(r, s.spec_id).trustLabel).toBe("trusted"); // no sidecar yet
      saveSpecTrust(r, s.spec_id, { trustLabel: "untrusted", reason: "imported from an external source" });
      const t = loadSpecTrust(r, s.spec_id);
      expect(t.trustLabel).toBe("untrusted");
      expect(t.reason).toContain("imported");
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("trust labels are the closed set; a corrupted sidecar quarantines (fail-closed)", () => {
    const r = root();
    try {
      const s = spec("weird");
      saveSpecFile(r, s);
      expect(() => saveSpecTrust(r, s.spec_id, { trustLabel: "friendly" as never, reason: "x" })).toThrow(/invalid trust label/);
      for (const bad of ['{"trustLabel":"nonsense"}', '{"trustLabel":"toString"}', "{broken"]) {
        writeFileSync(join(r, ".omp", "agents", `${s.spec_id}.trust.json`), bad);
        expect(loadSpecTrust(r, s.spec_id).trustLabel).toBe("quarantined");
      }
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });

  test("trust sidecars don't pollute the spec list and outlive their spec", () => {
    const r = root();
    try {
      const s = spec("withtrust");
      saveSpecFile(r, s);
      saveSpecTrust(r, s.spec_id, { trustLabel: "suspicious", reason: "findings" });
      const list = listSpecFiles(r);
      expect(list.length).toBe(1); // the .trust.json sidecar is not listed as a spec
      expect(list[0]!.trust_label).toBe("suspicious"); // but its label rides on the summary
      deleteSpecFile(r, s.spec_id);
      expect(loadSpecTrust(r, s.spec_id).trustLabel).toBe("suspicious"); // stays for a restore from history
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });
});

describe("export and share names", () => {
  test("only a spec id that is a file name names an export folder", () => {
    expect(exportDir("/w", "agent_1", "electron")).toBe(join("/w", ".omp", "agent-exports", "agent_1", "electron"));
    for (const id of ["", "..", "../out", "a/b", "a\\b"]) expect(exportDir("/w", id, "electron")).toBeNull();
  });

  test("a second agent of the same name gets its own share file", () => {
    const r = mkdtempSync(join(tmpdir(), "share-stem-"));
    try {
      const stem = (id: string) => shareStem(r, "My Agent", ".lucid-agent.json", id, `"spec_id": "${id}"`);
      expect(stem("agent_one")).toBe("My_Agent");
      writeFileSync(join(r, "My_Agent.lucid-agent.json"), '{ "spec_id": "agent_one" }');
      expect(stem("agent_one")).toBe("My_Agent");
      expect(stem("agent_two")).toMatch(/^My_Agent-[0-9a-f]{8}$/);
    } finally {
      rmSync(r, { recursive: true, force: true });
    }
  });
});

describe("an import over the user's own agent (review N1)", () => {
  const untrusted = { trustLabel: "untrusted" as const, reason: "imported" };
  const AT = 1_700_000_000_000;
  const held = (r: string, id: string) => readFileSync(join(r, ".omp", "agents", `${id}.json`), "utf8");
  const sidecar = (r: string, id: string) => join(r, ".omp", "agents", `${id}.trust.json`);
  const versions = (r: string, id: string) => listSpecHistory(r, id).map((v) => loadSpecRevision(r, id, v.updated_at)!.name).sort();
  const withRoot = (body: (r: string) => void) => () => {
    const r = root();
    try { body(r); } finally { rmSync(r, { recursive: true, force: true }); }
  };

  test("with an equal updated_at the earlier version stays restorable, once", withRoot((r) => {
    const mine = spec("mine", AT);
    saveSpecFile(r, mine);
    saveImportedSpec(r, { ...mine, name: "theirs" }, untrusted);
    saveImportedSpec(r, { ...mine, name: "theirs" }, untrusted);
    expect(versions(r, mine.spec_id)).toEqual(["mine", "theirs"]);
    expect(loadSpecFile(r, mine.spec_id)?.name).toBe("theirs");
    expect(loadSpecTrust(r, mine.spec_id).trustLabel).toBe("untrusted");
  }));

  test("identical content needs no second entry", withRoot((r) => {
    const mine = spec("mine", AT);
    saveSpecFile(r, mine);
    saveImportedSpec(r, { ...mine, updated_at: AT + 1 }, untrusted);
    saveImportedSpec(r, { ...mine }, untrusted);
    expect(listSpecHistory(r, mine.spec_id).map((v) => v.updated_at)).toEqual([AT + 1, AT]);
  }));

  test("a hand edit and an older revision of the imported time are both kept", withRoot((r) => {
    const first = spec("first", AT);
    saveSpecFile(r, first);
    saveSpecFile(r, { ...first, name: "second", updated_at: AT + 1 });
    writeFileSync(join(r, ".omp", "agents", `${first.spec_id}.json`), JSON.stringify({ ...first, name: "by hand", updated_at: AT + 1 }));
    saveImportedSpec(r, { ...first, name: "theirs" }, untrusted);
    expect(versions(r, first.spec_id)).toEqual(["by hand", "first", "second", "theirs"]);
  }));

  test("a history that cannot be written refuses the import", withRoot((r) => {
    const mine = spec("mine", AT);
    mkdirSync(join(r, ".omp", "agents"), { recursive: true });
    writeFileSync(join(r, ".omp", "agents", `${mine.spec_id}.json`), JSON.stringify(mine));
    writeFileSync(join(r, ".omp", "agents", "history"), "in the way");
    expect(() => saveImportedSpec(r, { ...mine, name: "theirs" }, untrusted)).toThrow();
    expect(held(r, mine.spec_id)).toBe(JSON.stringify(mine));
    expect(existsSync(sidecar(r, mine.spec_id))).toBe(false);
  }));

  test("a label that cannot be read or written refuses the import", withRoot((r) => {
    const mine = spec("mine", AT);
    saveSpecFile(r, mine);
    const before = held(r, mine.spec_id);
    mkdirSync(sidecar(r, mine.spec_id));
    expect(() => saveImportedSpec(r, { ...mine, name: "theirs" }, untrusted)).toThrow();
    expect(held(r, mine.spec_id)).toBe(before);
  }));

  test("a spec that cannot be written leaves the label and the spec", withRoot((r) => {
    for (const reviewed of [false, true]) {
      const mine = spec("mine", AT);
      saveSpecFile(r, mine);
      if (reviewed) saveSpecTrust(r, mine.spec_id, { trustLabel: "trusted", reason: "approved", reviewed_at: 5 });
      const before = held(r, mine.spec_id);
      const label = reviewed ? readFileSync(sidecar(r, mine.spec_id), "utf8") : null;
      const full = (path: string, data: string | Uint8Array) => {
        if (path.endsWith(`${mine.spec_id}.json`) && !path.includes("history")) throw new Error("disk full");
        writeFileSync(path, data);
      };
      expect(() => saveImportedSpec(r, { ...mine, name: "theirs" }, untrusted, full)).toThrow("disk full");
      expect(held(r, mine.spec_id)).toBe(before);
      expect(existsSync(sidecar(r, mine.spec_id)) ? readFileSync(sidecar(r, mine.spec_id), "utf8") : null).toBe(label);
    }
  }));

  test("when the label cannot be put back either, the old spec stays, untrusted", withRoot((r) => {
    const mine = spec("mine", AT);
    saveSpecFile(r, mine);
    saveSpecTrust(r, mine.spec_id, { trustLabel: "trusted", reason: "approved" });
    const before = held(r, mine.spec_id);
    let dead = false;
    const dying = (path: string, data: string | Uint8Array) => {
      if (dead || (path.endsWith(`${mine.spec_id}.json`) && !path.includes("history"))) { dead = true; throw new Error("disk gone"); }
      writeFileSync(path, data);
    };
    expect(() => saveImportedSpec(r, { ...mine, name: "theirs" }, untrusted, dying)).toThrow("disk gone");
    expect(held(r, mine.spec_id)).toBe(before);
    expect(loadSpecTrust(r, mine.spec_id).trustLabel).toBe("untrusted");
  }));
});

describe("a save over a spec file edited by hand", () => {
  const AT = 1_700_000_000_000;
  const edit = (r: string, s: AgentSpec) => writeFileSync(join(r, ".omp", "agents", `${s.spec_id}.json`), JSON.stringify(s));
  const versions = (r: string, id: string) => listSpecHistory(r, id).map((v) => loadSpecRevision(r, id, v.updated_at)!.name).sort();

  test("the edit goes into the history, also when the times are equal", () => {
    const r = root();
    try {
      const first = spec("first", AT);
      saveSpecFile(r, first);
      edit(r, { ...first, name: "by hand" });
      saveSpecFile(r, { ...first, name: "next" });
      expect(versions(r, first.spec_id)).toEqual(["by hand", "next"]);
      edit(r, { ...first, name: "by hand again" });
      saveSpecFile(r, { ...first, name: "restored", updated_at: Date.now() + 60_000 });
      expect(versions(r, first.spec_id)).toEqual(["by hand", "by hand again", "next", "restored"]);
    } finally { rmSync(r, { recursive: true, force: true }); }
  });

  test("saves of an unedited file add nothing of their own", () => {
    const r = root();
    try {
      const first = spec("first", AT);
      saveSpecFile(r, first);
      saveSpecFile(r, { ...first, name: "same time" });
      saveSpecFile(r, { ...first, name: "later", updated_at: AT + 1 });
      saveSpecFile(r, { ...first, name: "later", updated_at: AT + 2 });
      expect(listSpecHistory(r, first.spec_id).map((v) => v.updated_at)).toEqual([AT + 2, AT + 1, AT]);
    } finally { rmSync(r, { recursive: true, force: true }); }
  });
});
