// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/attach_ui.test.ts - P-ATTACH.1 (ADR-0598): the file-type icons, the chip tooltip text and
// the tray's limits and image routing, against an injected fake bridge.

import { describe, expect, test } from "bun:test";
import { ATTACH_EXT, ATTACH_LIMITS, type AttachPolicyView, type StagedAttachment, type StageResult } from "../attach_kinds.ts";
import { adoptStagedIds, chipTip, createTrayModel, effectivePolicy, fileIconSvg, ICON_KINDS, isAttachShortcut, isHiddenPath, isRoutedImage, missingFilesNote, sentFileMeta, viewOfName, viewOfSentMeta, viewOfStaged, type AttachBridge, type AttachDescribeResult } from "./attach_ui.ts";
import { parseTip } from "./tip_text.ts";

const ON: AttachPolicyView = { enabled: true, files: 10, bytes: 25 * 1024 * 1024, retentionDays: 7 };

function staged(name: string, id: string): StagedAttachment {
  return { id, name, ext: name.split(".").pop() ?? "", kind: "markdown", label: "Markdown document", bytes: 5, stagedPath: `C:\\LUCID\\attachments\\${id}\\${name}`, chars: 5, truncated: false };
}

function fake(opts: { policy?: AttachPolicyView | null; stage?: (name: string) => StageResult | null | Promise<StageResult | null>; describe?: (ids: string[]) => AttachDescribeResult | null } = {}) {
  const stagedNames: string[] = [];
  const removed: string[] = [];
  const described: string[][] = [];
  let n = 0;
  const bridge: AttachBridge = {
    attachmentPolicy: async () => (opts.policy === undefined ? ON : opts.policy),
    attachmentStage: async (f) => { stagedNames.push(f.name); return opts.stage ? opts.stage(f.name) : { ok: true, attachment: staged(f.name, `a${++n}`) }; },
    attachmentRemove: async (id) => { removed.push(id); return true; },
    attachmentDescribe: async (ids) => { described.push(ids); return opts.describe ? opts.describe(ids) : null; },
    pathForFile: () => null,
  };
  return { bridge, stagedNames, removed, described };
}

const file = (name: string, body = "hello", type = ""): File => new File([body], name, { type });
const readBase64 = async (f: File): Promise<string> => Buffer.from(await f.arrayBuffer()).toString("base64");

describe("file-type icons", () => {
  test("every kind in ATTACH_EXT, plus other, has its own icon", () => {
    const kinds = new Set(Object.values(ATTACH_EXT).map((i) => i.kind));
    for (const k of kinds) expect(ICON_KINDS).toContain(k);
    expect(ICON_KINDS).toContain("other");
    const svgs = ICON_KINDS.map((k) => fileIconSvg(k, "zz"));
    expect(new Set(svgs).size).toBe(ICON_KINDS.length);
    for (const k of ICON_KINDS) expect(fileIconSvg(k, "zz")).toContain(`fi-${k}`);
  });

  test("a known kind ignores the extension; the catch-all shows it", () => {
    expect(fileIconSvg("pdf", "a")).toBe(fileIconSvg("pdf", "b"));
    expect(fileIconSvg("other", "dwg")).toContain(">DWG</text>");
    expect(fileIconSvg("other", "dwg")).not.toBe(fileIconSvg("other", "stl"));
  });

  test("the catch-all escapes the extension and keeps at most four characters", () => {
    const svg = fileIconSvg("other", `<b>"x`);
    expect(svg).toContain("&lt;B&gt;");
    expect(svg).not.toContain("<B>");
    expect(fileIconSvg("other", "abcdefg")).toContain(">ABCD</text>");
  });

  test("no extension draws dots, and an unknown kind is the catch-all", () => {
    expect(fileIconSvg("other", "")).not.toContain("<text");
    expect(fileIconSvg("nonsense", "q")).toContain("fi-other");
  });
});

describe("chip tooltip", () => {
  test("names the source path, the type, the size and the managed copy", () => {
    const a = { ...staged("plan.md", "a1"), sourcePath: "C:\\Users\\me\\plan.md", chars: 1234 };
    const t = parseTip(chipTip(viewOfStaged(a)));
    expect(t.title).toBe("plan.md");
    expect(t.desc.split("\n")).toEqual([
      "Source: C:\\Users\\me\\plan.md",
      "Type: .md (Markdown document)",
      "Size: 5 B",
      `Copy: ${a.stagedPath} (kept 7 days)`,
      "Text: 1,234 characters",
    ]);
  });

  test("without a source path it says the browser hides it", () => {
    const t = parseTip(chipTip(viewOfStaged(staged("x.md", "a1"))));
    expect(t.desc).toContain("Source: Not available in the browser");
  });

  test("a blocked file shows why, and no copy line", () => {
    const v = { ...viewOfName("setup.exe", 2048), state: "blocked" as const, reason: "Programs cannot be attached." };
    const t = parseTip(chipTip(v));
    expect(t.desc).toContain("Blocked: Programs cannot be attached.");
    expect(t.desc).not.toContain("Copy:");
    expect(t.desc).toContain("Type: .exe (.exe file)");
  });

  test("a pipe in the file name stays in the title", () => {
    const t = parseTip(chipTip(viewOfStaged(staged("a|b.md", "a1"))));
    expect(t.title).toBe("a|b.md");
    expect(t.desc.startsWith("Source:")).toBe(true);
  });

  test("a truncated file says the agent can read the rest", () => {
    const t = parseTip(chipTip(viewOfStaged({ ...staged("big.md", "a1"), truncated: true, chars: 1 })));
    expect(t.desc).toContain("Text: 1 character (the prompt carries the first part");
  });

  test("a file the engine cleaned says so; a clean one does not (P-ATTACH.2)", () => {
    const t = parseTip(chipTip(viewOfStaged({ ...staged("plan.docx", "a1"), hiddenRemoved: 3 })));
    expect(t.desc).toContain("Cleaned: 3 invisible characters (zero-width or text-direction marks) removed before the scan");
    expect(parseTip(chipTip(viewOfStaged(staged("plan.docx", "a1")))).desc).not.toContain("Cleaned:");
  });
});

describe("tray", () => {
  test("stages files and returns their ids", async () => {
    const f = fake();
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    await tray.add([file("a.md"), file("b.ts")]);
    expect(f.stagedNames).toEqual(["a.md", "b.ts"]);
    expect(tray.ids()).toEqual(["a1", "a2"]);
    expect(tray.items().every((i) => i.state === "ready")).toBe(true);
  });

  // P-PICK.1 (ADR-0786): a picked element's chip shows its selector; the staged file keeps LUCID's own name, which is
  // what the prompt's trusted header line carries.
  test("a display label names the chip while the file keeps its own name", async () => {
    const f = fake();
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    const doc = file("picked-element-1.md");
    await tray.add([doc, file("plain.md")], { display: new Map([[doc, "button.buy|now"]]) });
    expect(f.stagedNames).toEqual(["picked-element-1.md", "plain.md"]);
    const [picked, plain] = tray.items();
    expect(picked).toMatchObject({ name: "picked-element-1.md", display: "button.buy|now", state: "ready" });
    expect(plain!.display).toBeUndefined();
    const t = parseTip(chipTip(picked!));
    expect(t.title).toBe("button.buy|now");
    expect(t.desc.split("\n")[0]).toBe("File: picked-element-1.md");
    expect(parseTip(chipTip(plain!)).desc).not.toContain("File:");
  });

  test("enforces the file count, images on the bar included", async () => {
    const f = fake({ policy: { ...ON, files: 3 } });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, imageCount: () => 1, readBase64 });
    await tray.add([file("a.md"), file("b.md"), file("c.md")]);
    expect(f.stagedNames).toEqual(["a.md", "b.md"]);
    const c = tray.items().find((i) => i.name === "c.md")!;
    expect(c.state).toBe("blocked");
    expect(c.reason).toContain("Up to 3 files per message");
  });

  test("enforces the size limit before anything is sent to the engine", async () => {
    const f = fake({ policy: { ...ON, bytes: 10 } });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    await tray.add([file("big.txt", "x".repeat(11)), file("ok.txt", "x".repeat(10))]);
    expect(f.stagedNames).toEqual(["ok.txt"]);
    expect(tray.items().find((i) => i.name === "big.txt")?.reason).toContain("larger than the 10 B limit");
  });

  test("a policy above the hard limits is clamped to them", () => {
    expect(effectivePolicy({ enabled: true, files: 500, bytes: 1e12, retentionDays: 30 })).toEqual({ enabled: true, files: ATTACH_LIMITS.files, bytes: ATTACH_LIMITS.bytes, retentionDays: 30 });
    expect(effectivePolicy(null).enabled).toBe(false);
  });

  test("routes images to the bar's image path and counts them toward the limit", async () => {
    const f = fake({ policy: { ...ON, files: 2 } });
    const routed: string[] = [];
    const tray = createTrayModel({ bridge: f.bridge, onImages: (files) => routed.push(...files.map((x) => x.name)), readBase64 });
    await tray.add([file("shot.png", "png", "image/png"), file("a.md"), file("b.md")]);
    expect(routed).toEqual(["shot.png"]);
    expect(f.stagedNames).toEqual(["a.md"]);
    expect(tray.items().find((i) => i.name === "b.md")?.state).toBe("blocked");
  });

  test("an SVG or HEIC is staged as a file, not sent down the image path", () => {
    expect(isRoutedImage("logo.svg", "image/svg+xml")).toBe(false);
    expect(isRoutedImage("photo.heic", "image/heic")).toBe(false);
    expect(isRoutedImage("photo.jpg", "image/jpeg")).toBe(true);
    expect(isRoutedImage("", "image/png")).toBe(true);
    expect(isRoutedImage("notes.md", "image/png")).toBe(false);
  });

  test("refused formats and an off policy block without staging; images still route", async () => {
    const off = fake({ policy: { ...ON, enabled: false } });
    const routed: string[] = [];
    const tray = createTrayModel({ bridge: off.bridge, onImages: (files) => routed.push(...files.map((x) => x.name)), readBase64 });
    await tray.add([file("a.md"), file("setup.exe"), file("p.gif", "g", "image/gif")]);
    expect(off.stagedNames).toEqual([]);
    expect(routed).toEqual(["p.gif"]);
    expect(tray.items().map((i) => i.state)).toEqual(["blocked", "blocked"]);
    expect(tray.items()[1]!.reason).toBe("Programs cannot be attached.");
  });

  test("an unreachable engine reads as attachments off (fail-closed)", async () => {
    const f = fake({ policy: null });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    await tray.add([file("a.md")]);
    expect(f.stagedNames).toEqual([]);
    expect(tray.items()[0]!.state).toBe("blocked");
  });

  test("the engine's refusal and its silence both block the file", async () => {
    const f = fake({ stage: (name) => (name === "bad.md" ? { ok: false, error: "Hidden instructions were found.", blocked: true } : null) });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    await tray.add([file("bad.md"), file("lost.md")]);
    expect(tray.items().map((i) => [i.state, i.reason])).toEqual([
      ["blocked", "Hidden instructions were found."],
      ["blocked", "LUCID's engine did not answer. Remove the file and add it again."],
    ]);
    expect(tray.ids()).toEqual([]);
  });

  test("an unreadable file is blocked", async () => {
    const f = fake();
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64: async () => { throw new Error("gone"); } });
    await tray.add([file("a.md")]);
    expect(f.stagedNames).toEqual([]);
    expect(tray.items()[0]!.reason).toBe("The file could not be read.");
  });

  test("a held send keeps the files until it is accepted", async () => {
    const f = fake();
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    await tray.add([file("a.md"), file("b.md")]);
    const held = tray.hold().map((a) => a.id);
    expect(held).toEqual(["a1", "a2"]);
    expect(tray.ids()).toEqual([]);
    expect(tray.items().map((i) => i.state)).toEqual(["sending", "sending"]);
    tray.settle(held, false);
    expect(tray.ids()).toEqual(["a1", "a2"]);
    tray.settle(tray.hold().map((a) => a.id), true);
    expect(tray.items()).toEqual([]);
    expect(f.removed).toEqual([]); // an accepted send's copies stay for the agent
  });

  test("remove drops the engine copy, also for a file removed while it was staging", async () => {
    const slow = Promise.withResolvers<StageResult>();
    const called = Promise.withResolvers<void>();
    const f = fake({ stage: (name) => { if (name !== "slow.md") return { ok: true, attachment: staged(name, "fast") }; called.resolve(); return slow.promise; } });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    const done = tray.add([file("slow.md")]);
    await called.promise; // the engine has the file; the user removes it before the answer
    tray.remove(tray.items()[0]!.key);
    slow.resolve({ ok: true, attachment: staged("slow.md", "late") });
    await done;
    expect(tray.items()).toEqual([]);
    expect(f.removed).toEqual(["late"]);
    await tray.add([file("x.md")]);
    tray.remove(tray.items()[0]!.key);
    expect(f.removed).toEqual(["late", "fast"]);
  });

  test("take and restore move ready files off the bar and back", async () => {
    const f = fake({ stage: (name) => (name === "bad.md" ? { ok: false, error: "no" } : { ok: true, attachment: staged(name, name) }) });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    await tray.add([file("a.md"), file("bad.md")]);
    const taken = tray.take();
    expect(taken.map((a) => a.id)).toEqual(["a.md"]);
    expect(tray.items()).toEqual([]);
    tray.restore(taken);
    tray.restore(taken); // twice is once
    expect(tray.ids()).toEqual(["a.md"]);
  });
});

describe("adopting already-staged files (P-ATTACH.1: Update on a queued lane prompt)", () => {
  test("adopt puts staged files back as ready without uploading them, and applies the limits", async () => {
    const f = fake({ policy: { ...ON, files: 3, bytes: 100 } });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, imageCount: () => 1, readBase64 });
    const big = { ...staged("big.md", "b"), bytes: 101 };
    const r = await tray.adopt([staged("a.md", "a"), big, staged("c.md", "c"), staged("d.md", "d"), staged("a.md", "a")]);
    expect(r).toEqual({ adopted: 2, refused: 2 });
    expect(f.stagedNames).toEqual([]); // nothing was uploaded again
    expect(tray.ids()).toEqual(["a", "c"]);
    expect(tray.items().map((i) => [i.name, i.state])).toEqual([["a.md", "ready"], ["big.md", "blocked"], ["c.md", "ready"], ["d.md", "blocked"]]);
    expect(tray.items().find((i) => i.name === "big.md")?.reason).toContain("larger than the 100 B limit");
    expect(tray.items().find((i) => i.name === "d.md")?.reason).toBe("Up to 3 files per message, images included.");
    expect(await tray.adopt([staged("a.md", "a")])).toEqual({ adopted: 0, refused: 0 }); // already on the bar
    tray.remove(tray.items().find((i) => i.name === "d.md")!.key);
    expect(f.removed).toEqual([]); // dismissing a blocked chip never deletes the engine's copy
  });

  test("adopt with attachments off or an unreachable engine adopts nothing (fail-closed)", async () => {
    for (const policy of [{ ...ON, enabled: false }, null]) {
      const tray = createTrayModel({ bridge: fake({ policy }).bridge, onImages: () => {}, readBase64 });
      expect(await tray.adopt([staged("a.md", "a")])).toEqual({ adopted: 0, refused: 1 });
      expect(tray.ids()).toEqual([]);
    }
  });

  test("the Update path: existing files come back as chips, expired ones get one note", async () => {
    const f = fake({ describe: (ids) => ({ ok: true, attachments: ids.filter((id) => id !== "gone1" && id !== "gone2").map((id) => staged(`${id}.md`, id)), missing: ["gone1", "gone2"] }) });
    const tray = createTrayModel({ bridge: f.bridge, onImages: () => {}, readBase64 });
    const r = await adoptStagedIds(tray, f.bridge, ["a", "gone1", "b", "gone2"]);
    expect(f.described).toEqual([["a", "gone1", "b", "gone2"]]);
    expect(r).toEqual({ ready: 2, refused: 0, missing: 2, note: "2 attached files are no longer available; add them again." });
    expect(tray.ids()).toEqual(["a", "b"]);
    expect(f.stagedNames).toEqual([]);
  });

  test("the Update path ignores files the prompt did not carry, and an engine that does not answer brings none back", async () => {
    const extra = fake({ describe: () => ({ ok: true, attachments: [staged("a.md", "a"), staged("x.md", "x")], missing: [] }) });
    const t1 = createTrayModel({ bridge: extra.bridge, onImages: () => {}, readBase64 });
    expect((await adoptStagedIds(t1, extra.bridge, ["a"])).ready).toBe(1);
    expect(t1.ids()).toEqual(["a"]);

    const silent = fake();
    const t2 = createTrayModel({ bridge: silent.bridge, onImages: () => {}, readBase64 });
    const r = await adoptStagedIds(t2, silent.bridge, ["a"]);
    expect(r).toEqual({ ready: 0, refused: 0, missing: 1, note: "LUCID's engine did not answer. 1 attached file was not brought back; add it again." });
    expect(t2.items()).toEqual([]);

    const none = await adoptStagedIds(t2, silent.bridge, []);
    expect(none.note).toBeNull();
    expect(silent.described).toEqual([["a"]]); // no ids, no call
  });

  test("missingFilesNote", () => {
    expect(missingFilesNote(0)).toBeNull();
    expect(missingFilesNote(1)).toBe("1 attached file is no longer available; add it again.");
    expect(missingFilesNote(3)).toBe("3 attached files are no longer available; add them again.");
  });
});

describe("files on a lane's user turn (P-ATTACH.1)", () => {
  test("the turn keeps display data only: no paths, no text", () => {
    const a = { ...staged("plan.md", "a1"), sourcePath: "C:\\Users\\me\\plan.md", chars: 900 };
    const meta = sentFileMeta([a]);
    expect(meta).toEqual([{ name: "plan.md", ext: "md", kind: "markdown", bytes: 5 }]);
    expect(JSON.stringify(meta)).not.toContain("C:\\");
  });

  test("its chip is read-only and its tooltip names type and size, without a source line", () => {
    const v = viewOfSentMeta({ name: "plan.md", ext: "md", kind: "markdown", bytes: 2048 });
    expect(v.state).toBe("sent");
    const t = parseTip(chipTip(v));
    expect(t.title).toBe("plan.md");
    expect(t.desc).toBe("Type: .md (Markdown document)\nSize: 2.0 KB");
  });
});

describe("small rules", () => {
  test("Ctrl+U and Cmd+U open the picker; with Shift or Alt they do not", () => {
    const k = (o: Partial<KeyboardEvent>) => ({ key: "u", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...o });
    expect(isAttachShortcut(k({ ctrlKey: true }))).toBe(true);
    expect(isAttachShortcut(k({ metaKey: true, key: "U" }))).toBe(true);
    expect(isAttachShortcut(k({ ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(isAttachShortcut(k({}))).toBe(false);
  });

  test("hidden folders and dotfiles are skipped by a folder add", () => {
    expect(isHiddenPath("proj/.git/config")).toBe(true);
    expect(isHiddenPath("proj/.env")).toBe(true);
    expect(isHiddenPath("proj/src/index.ts")).toBe(false);
  });
});
