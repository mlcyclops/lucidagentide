// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_craft.ts - P-WORLDS.KG4 (ADR-0710): the crafting table's flow, one guide step at a time. The
// user says what to build, picks documents (or a folder, or just the idea), and the engine drafts new idea pages for a
// target knowledge graph (bridge.kgwDraft). With "add as soon as they are ready" on (the default) the draft is
// committed right away; otherwise the guide offers the draft's follow-up questions (an answer refines the draft), the
// draft window (kgw_draft_popup.ts) and "Add them now". A commit hands the new page ids to the view (onCommitted).
//
// Files are filtered by name first (PDF, Word .docx, Markdown, text, web pages; legacy formats refused with the
// attachments table's reason), capped (40 files, 25 MB together), staged one by one (bridge.attachmentStage, scanned
// fail-closed by the engine) and only then drafted. Every async step checks a generation so a closed or restarted
// flow drops late answers; a commit that landed is reported even when the guide was closed meanwhile.
//
// P-WORLDS.KG10 (ADR-0715): the goal step also offers "Craft a fishing pole", which closes the flow (and its guide
// card) and hands over to the rod dialog (kgw_rod_craft.ts) through deps.rods.

import { ATTACH_LIMITS, attachExt, attachRefusal, type StageResult } from "../attach_kinds.ts";
import type { KgDraft, KgwCommitView, KgwTarget } from "../kgw_draft.ts";
import { pickFiles, readFileBase64 } from "./attach_ui.ts";
import { bridge, type PersonalGraphData } from "./bridge.ts";
import { kbToGraphData } from "./kb_graph_data.ts";
import type { KgwGuideHandle, KgwGuideStep, KgwGuideValues } from "./kgw_guide.ts";
import { openDraftPopup, type DraftPopup } from "./kgw_draft_popup.ts";

export interface KgwCraftDeps {
  guide: KgwGuideHandle;
  /** The Knowledge World stage; the popup mounts inside it. */
  stage: HTMLElement;
  /** The commit landed: the view shows the target graph, phases in the new pages, flies to them, grants a reward. */
  onCommitted(r: { kgId: string; kgName: string; pageIds: string[]; links: number; quarantined: string[] }): void;
  /** The guide's name, for "Ask <name> to change the draft" (default "Mini Lucid"). */
  avatarName?: () => string;
  /** "Craft a fishing pole": the flow has closed; the view opens the rod dialog (kgw_rod_craft.ts). */
  rods(): void;
}

export interface KgwCraftProbe {
  open: boolean;
  step: string | null;
  target: { kgId: string; kgName: string } | null;
  auto: boolean;
  draft: { pages: number; links: number; questions: number } | null;
  popup: boolean;
  error: string | null;
}

export interface KgwCraft {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the popup first (true), else false. */
  escape(): boolean;
  probe(): KgwCraftProbe;
}

const TITLE = "Crafting table";
/** The kinds the crafting table reads. */
const READ_EXT: ReadonlySet<string> = new Set(["pdf", "docx", "md", "markdown", "txt", "html", "htm"]);
export const CRAFT_FILES_MAX = 40;
export const CRAFT_BYTES_MAX = 25 * 1024 * 1024;
const GOAL_MAX = 8000; // KGW_GOAL_MAX in desktop/kgw_draft.ts (an engine module, not importable here)
const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

/** PURE: the files the crafting table will read, and one line about the rest ("" when nothing was left out). */
export function craftFiles(files: readonly { name: string; size: number }[]): { keep: number[]; skipped: string } {
  const keep: number[] = [];
  let refused = 0, otherKind = 0, tooBig = 0, overCap = 0, total = 0;
  let reason = "";
  files.forEach((f, i) => {
    const why = attachRefusal(f.name);
    if (why) { refused++; reason ||= why; return; }
    if (!READ_EXT.has(attachExt(f.name))) { otherKind++; return; }
    if (f.size > ATTACH_LIMITS.bytes) { tooBig++; return; }
    if (keep.length >= CRAFT_FILES_MAX || total + f.size > CRAFT_BYTES_MAX) { overCap++; return; }
    total += f.size;
    keep.push(i);
  });
  const parts: string[] = [];
  if (refused) parts.push(`${plural(refused, "file", "files")} refused (${reason.replace(/\.$/, "")})`);
  if (otherKind) parts.push(`${plural(otherKind, "file", "files")} of another kind`);
  if (tooBig) parts.push(`${plural(tooBig, "file", "files")} too large`);
  if (overCap) parts.push(`${plural(overCap, "file", "files")} past the ${CRAFT_FILES_MAX} file or 25 MB limit`);
  return { keep, skipped: parts.length ? `I skipped ${parts.join(", ")}.` : "" };
}

type Source = "files" | "folder" | "idea";

export function createCraft(deps: KgwCraftDeps): KgwCraft {
  const { guide } = deps;
  let opened = false;
  let gen = 0;
  let step: string | null = null;
  let kgs: KgwTarget[] = [];
  let target: { kgId: string; kgName: string } | null = null;
  let auto = true;
  let goal = "";
  let source: Source = "idea";
  let files: File[] = [];
  let skipped = "";
  let draft: KgDraft | null = null;
  let popup: DraftPopup | null = null;
  let error: string | null = null;
  let retry: (() => void) | null = null;
  /** What to start once a target is chosen (the user picked a source before any writable graph existed). */
  let pending: Source | null = null;
  let question = "";
  /** The commit the draft window made, shown as the done step once the window has faded out. */
  let done: KgwCommitView | null = null;

  /** The answer of an async step still belongs to this run, and the guide card still shows the flow. */
  const alive = (g: number): boolean => g === gen && isOpen();
  const kgName = (): string => target?.kgName ?? "a new graph";

  function show(s: KgwGuideStep): void {
    step = s.id;
    guide.show(TITLE, [s], onAction);
  }

  function busy(id: string, text: string, note?: string): void {
    show({ id, text, actions: [], busy: true, ...(note ? { note } : {}) });
  }

  function fail(message: string, again: (() => void) | null): void {
    error = message;
    retry = again;
    show({
      id: "error", text: message, ...(skipped ? { note: skipped } : {}),
      actions: [...(again ? [{ id: "retry", label: "Try again", primary: true }] : []), { id: "over", label: "Start over", primary: !again }],
    });
  }

  function showGoal(note?: string): void {
    error = null;
    show({
      id: "goal",
      text: "What would you like to build? Tell me in a sentence, then pick what I should read.",
      ...(note ? { note } : {}),
      input: { id: "goal", placeholder: "For example: a plan for a backyard vegetable garden", multiline: true, value: goal },
      check: { id: "auto", label: target ? `Add them to ${target.kgName} right away` : "Add the new ideas right away", checked: auto },
      actions: [
        { id: "files", label: "Read documents", primary: true },
        { id: "folder", label: "Read a folder" },
        { id: "idea", label: "Just my idea" },
        { id: "graph", label: target ? "Change graph" : "Pick a graph" },
        { id: "rods", label: "Craft a fishing pole" },
      ],
    });
  }

  function showTarget(note?: string): void {
    show({
      id: "target",
      text: "Which knowledge graph should the new ideas join?",
      ...(note ? { note } : {}),
      actions: [
        ...kgs.map((k) => ({ id: `kg:${k.kg_id}`, label: k.name, primary: k.kg_id === target?.kgId })),
        { id: "new", label: "New graph", primary: kgs.length === 0 },
        { id: "back", label: "Back" },
      ],
    });
  }

  function showNew(note?: string, value = ""): void {
    show({
      id: "new", text: "What should the new knowledge graph be called?", ...(note ? { note } : {}),
      input: { id: "name", placeholder: "Graph name", value },
      actions: [{ id: "create", label: "Create", primary: true }, { id: "back", label: "Back" }],
    });
  }

  function readyNote(d: KgDraft): string {
    const lines: string[] = [];
    if (d.questions.length) lines.push("Answer one to sharpen the draft.");
    if (d.withheld.length) lines.push(`I left out ${plural(d.withheld.length, "idea", "ideas")} that did not pass the security scan.`);
    if (skipped) lines.push(skipped);
    return lines.join(" ");
  }

  function showReady(): void {
    const d = draft;
    if (!d) { showGoal(); return; }
    error = null;
    const note = readyNote(d);
    show({
      id: "ready",
      text: `I drafted ${plural(d.pages.length, "new idea", "new ideas")} and ${plural(d.links.length, "connection", "connections")} to ${d.kgName || kgName()}.`,
      ...(note ? { note } : {}),
      chips: d.questions.map((q, i) => ({ id: String(i), label: q })),
      actions: [
        { id: "open", label: "Open the draft", primary: true },
        { id: "add", label: "Add them now" },
        { id: "over", label: "Start over" },
      ],
    });
  }

  function showAnswer(note?: string, value = ""): void {
    show({
      id: "answer", text: question, ...(note ? { note } : {}),
      input: { id: "answer", placeholder: "Your answer", value },
      actions: [{ id: "refine", label: "Refine", primary: true }, { id: "back", label: "Back" }],
    });
  }

  function showDone(r: KgwCommitView): void {
    const n = Object.keys(r.pageIds).length;
    show({
      id: "done",
      text: `Added ${plural(n, "idea", "ideas")} to ${r.kgName}. Look outside!`,
      ...(r.quarantined.length ? { note: `${plural(r.quarantined.length, "idea", "ideas")} did not pass the final security scan and stayed out.` } : {}),
      actions: [{ id: "see", label: "See them", primary: true }],
    });
  }

  function startOver(): void {
    gen++;
    popup?.close();
    popup = null;
    draft = null;
    files = [];
    skipped = "";
    error = null;
    retry = null;
    showGoal();
  }

  async function loadTargets(): Promise<void> {
    const g = ++gen;
    busy("loading", "Getting your knowledge graphs ready.");
    const t = await bridge.kgwTargets();
    if (!alive(g)) return;
    if (!t) { fail("I could not reach your knowledge graphs.", () => void loadTargets()); return; }
    kgs = t.kgs.filter((k) => !k.read_only);
    const keep = target && kgs.find((k) => k.kg_id === target?.kgId);
    const pick = keep ?? kgs.find((k) => k.kg_id === t.active) ?? kgs[0];
    target = pick ? { kgId: pick.kg_id, kgName: pick.name } : null;
    showGoal();
  }

  async function createGraph(name: string): Promise<void> {
    const n = name.replace(/\s+/g, " ").trim();
    if (!n) { showNew("Give the graph a name first."); return; }
    const g = ++gen;
    busy("new", `Creating ${n}.`);
    const before = new Set(kgs.map((k) => k.kg_id));
    const r = await bridge.kbCreate(n);
    if (!alive(g)) return;
    if (!r) { showNew("I could not reach your knowledge graphs. Try again in a moment.", n); return; }
    if (r.error) { showNew(r.error, n); return; }
    const made = r.kgs.find((k) => !before.has(k.kg_id) && !k.read_only) ?? r.kgs.find((k) => k.name === n && !k.read_only);
    if (!made) { showNew("The graph was not created. Try another name.", n); return; }
    kgs = r.kgs.filter((k) => !k.read_only).map((k) => ({ kg_id: k.kg_id, name: k.name, read_only: k.read_only, pages: kgs.find((o) => o.kg_id === k.kg_id)?.pages ?? null }));
    target = { kgId: made.kg_id, kgName: made.name };
    afterTarget();
  }

  function afterTarget(): void {
    const p = pending;
    pending = null;
    if (p) void begin(p); else showGoal();
  }

  /** Leave the goal step: keep what was typed, then pick files (unless it is just the idea) and draft. */
  async function begin(s: Source): Promise<void> {
    if (!goal.trim()) { showGoal("Say what you want to build first."); return; }
    if (goal.length > GOAL_MAX) { showGoal(`That is a lot to read at once: keep it under ${GOAL_MAX.toLocaleString()} characters.`); return; }
    if (!target) { pending = s; showTarget("Pick a graph first, or start a new one."); return; }
    source = s;
    skipped = "";
    draft = null;
    if (s === "idea") { files = []; void stageAndDraft(); return; }
    const g = ++gen;
    const picked = await pickFiles({ folder: s === "folder" });
    if (!alive(g)) return;
    if (!picked.length) { showGoal(); return; }
    const { keep, skipped: line } = craftFiles(picked);
    skipped = line;
    files = keep.map((i) => picked[i]).filter((f): f is File => !!f);
    if (!files.length) {
      fail("None of those files can be read here. I read PDF, Word (.docx), Markdown, text and web pages.", () => void begin(source));
      return;
    }
    void stageAndDraft();
  }

  async function stageAndDraft(): Promise<void> {
    const t = target;
    if (!t) { showTarget(); return; }
    const g = ++gen;
    const ids: string[] = [];
    for (let i = 0; i < files.length; i++) {
      const f = files[i];
      if (!f) continue;
      busy("reading", files.length === 1 ? "Reading the file" : `Reading ${i + 1} of ${files.length} files`, skipped || undefined);
      let r: StageResult | null;
      try {
        const b64 = await readFileBase64(f);
        if (!alive(g)) return;
        r = await bridge.attachmentStage({ name: f.name, dataBase64: b64, ...(f.type ? { mimeType: f.type } : {}) });
      } catch {
        r = null;
      }
      if (!alive(g)) return;
      if (!r) { fail(`I could not read ${f.name}.`, () => void stageAndDraft()); return; }
      if (!r.ok) { fail(`${f.name}: ${r.error}`, () => void stageAndDraft()); return; }
      ids.push(r.attachment.id);
    }
    busy("reading", "Drafting the new ideas", skipped || undefined);
    const reply = await bridge.kgwDraft({ kgId: t.kgId, goal: goal.trim(), ...(ids.length ? { attachments: ids } : {}) });
    if (!alive(g)) return;
    if (!reply.ok) { fail(reply.error, () => void stageAndDraft()); return; }
    if (!reply.data.pages.length) { fail("I could not draft any ideas from that. Try saying more about the idea.", () => void stageAndDraft()); return; }
    draft = reply.data;
    error = null;
    if (auto) void commit(draft); else showReady();
  }

  /** Tell the view a commit landed. Called even when the guide was closed meanwhile: the pages are in the graph. */
  function report(r: KgwCommitView): void {
    deps.onCommitted({ kgId: r.kgId, kgName: r.kgName, pageIds: Object.values(r.pageIds), links: r.links, quarantined: r.quarantined });
  }

  async function commit(d: KgDraft): Promise<void> {
    const g = ++gen;
    busy("adding", `Adding the new ideas to ${d.kgName || kgName()}.`);
    const reply = await bridge.kgwCommit({ ...(target ? { kgId: target.kgId } : {}), draft: d });
    if (!reply.ok) { if (alive(g)) fail(reply.error, () => void commit(d)); return; }
    draft = null;
    report(reply.data);
    if (alive(g)) showDone(reply.data);
  }

  async function refine(instruction: string): Promise<KgDraft | { error: string }> {
    const d = draft;
    if (!d) return { error: "The draft is gone. Start over to make a new one." };
    const reply = await bridge.kgwRefine({ ...(target ? { kgId: target.kgId } : {}), draft: d, instruction });
    if (!reply.ok) return { error: reply.error };
    draft = reply.data;
    return reply.data;
  }

  async function answer(text: string): Promise<void> {
    const a = text.trim();
    if (!a) { showAnswer("Type an answer first."); return; }
    const g = ++gen;
    busy("answer", "Sharpening the draft");
    const r = await refine(`${question}\n${a}`);
    if (!alive(g)) return;
    if ("error" in r) { showAnswer(r.error, a); return; }
    showReady();
  }

  async function openPopup(): Promise<void> {
    const d = draft, t = target;
    if (!d || !t) { showGoal(); return; }
    const g = ++gen;
    busy("ready", "Opening the draft");
    const view = await bridge.kbGraph(t.kgId);
    if (!alive(g)) return;
    if (!view) { fail(`I could not open ${t.kgName}.`, () => void openPopup()); return; }
    const base: PersonalGraphData = kbToGraphData(view);
    show({ id: "editing", text: "The draft is open. Shape it there, then add it, or press Esc to come back here.", actions: [{ id: "back", label: "Back to the steps", primary: true }] });
    const me = openDraftPopup({
      host: deps.stage, kgName: t.kgName, base, draft: d,
      avatarName: deps.avatarName?.() ?? "Mini Lucid",
      refine,
      commit: async (next) => {
        const reply = await bridge.kgwCommit({ kgId: t.kgId, draft: next });
        if (!reply.ok) return reply.error;
        draft = null;
        done = reply.data;
        return null;
      },
      discard: () => { if (popup === me) { popup = null; startOver(); } },
      onChange: (next) => { draft = next; },
      onClose: () => { escape(); },
      onCommitted: () => {
        const r = done;
        done = null;
        if (popup === me) popup = null;
        if (!r) return;
        report(r);
        if (opened) showDone(r);
      },
    });
    popup = me;
  }

  function onAction(stepId: string, actionId: string, values: KgwGuideValues): void {
    if (!opened) return;
    if (stepId === "goal") {
      if (typeof values.goal === "string") goal = values.goal;
      if (typeof values.auto === "boolean") auto = values.auto;
      if (actionId === "graph") { pending = null; showTarget(); return; }
      if (actionId === "rods") { close(); deps.rods(); return; }
      if (actionId === "files" || actionId === "folder" || actionId === "idea") void begin(actionId);
      return;
    }
    if (stepId === "target") {
      if (actionId === "new") { showNew(); return; }
      if (actionId === "back") { pending = null; showGoal(); return; }
      const k = actionId.startsWith("kg:") ? kgs.find((x) => `kg:${x.kg_id}` === actionId) : undefined;
      if (k) { target = { kgId: k.kg_id, kgName: k.name }; afterTarget(); }
      return;
    }
    if (stepId === "new") {
      if (actionId === "back") { showTarget(); return; }
      if (actionId === "create") void createGraph(typeof values.name === "string" ? values.name : "");
      return;
    }
    if (stepId === "ready") {
      if (actionId.startsWith("chip:")) {
        const q = draft?.questions[Number(actionId.slice(5))];
        if (q) { question = q; showAnswer(); }
        return;
      }
      if (actionId === "open") { void openPopup(); return; }
      if (actionId === "add") { if (draft) void commit(draft); return; }
      if (actionId === "over") startOver();
      return;
    }
    if (stepId === "answer") {
      if (actionId === "back") { showReady(); return; }
      if (actionId === "refine") void answer(typeof values.answer === "string" ? values.answer : "");
      return;
    }
    if (stepId === "editing") { if (actionId === "back") escape(); return; }
    if (stepId === "error") {
      const again = retry;
      if (actionId === "retry" && again) { error = null; again(); return; }
      if (actionId === "over") startOver();
      return;
    }
    if (stepId === "done" && actionId === "see") close();
  }

  function isOpen(): boolean {
    if (!opened) return false;
    if (popup || guide.current() === step) return true;
    // The guide card was closed from outside (its X, Esc in it): the flow ends with it.
    opened = false;
    gen++;
    return false;
  }

  function escape(): boolean {
    if (!popup) return false;
    gen++;
    const p = popup;
    popup = null;
    p.close();
    if (opened) { if (draft) showReady(); else showGoal(); }
    return true;
  }

  function close(): void {
    if (!opened) return;
    opened = false;
    gen++;
    popup?.close();
    popup = null;
    if (step && guide.current() === step) guide.close();
    step = null;
  }

  return {
    open() {
      if (isOpen()) return;
      opened = true;
      error = null;
      retry = null;
      pending = null;
      done = null;
      void loadTargets();
    },
    close,
    isOpen,
    escape,
    probe: () => {
      const on = isOpen();
      return {
        open: on, step: on ? step : null, target, auto,
        draft: draft ? { pages: draft.pages.length, links: draft.links.length, questions: draft.questions.length } : null,
        popup: !!popup, error,
      };
    },
  };
}
