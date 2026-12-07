// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/remote_changes.ts - P-REMOTECHG.1 (ADR-0799): the hub half of Review changes and commit help for a
// remote agent (a spoke task shown as a lane, ADR-0551). The spoke's own engine computes everything
// (controller/changes.ts); this module asks for it through the remote-spokes hub plugin, which carries each request
// to the spoke agent inside the add-on's end-to-end sealed envelope (the relay sees ciphertext only), and checks
// what comes back before the renderer sees it. UI token only: dev.ts never lists these routes for the agent.
//
//   POST /api/remote-changes/review   {node, task}            recall scope. The parts of the spoke's review are
//                                     joined, checked against the size and sha256 the spoke stated, parsed into the
//                                     LaneReviewResult shape (anything else is refused), and each file scanned
//                                     fail-closed: a file the scanner flags keeps its name and loses its lines.
//   POST /api/remote-changes/notes    {node, task, notes}     drive scope. The line notes become ONE prompt
//                                     (lane_review.composeReviewPrompt, quotes fenced as untrusted), scanned
//                                     fail-closed here, then sent as the task's follow-up. The spoke scans it again.
//   POST /api/remote-changes/status   {node, task}            recall scope.  \
//   POST /api/remote-changes/draft    {node, task}            drive scope.    | the spoke's commit-status, commit-
//   POST /api/remote-changes/commit   {node, task, message}   drive scope.    | draft, commit and commit-fix routes;
//   POST /api/remote-changes/fix      {node, task}            drive scope.   /  their text is scanned before it shows.
//
// Scopes are the hub certificate's, re-read on every request (remote_spokes.checkHub, which also refuses a
// deactivated spoke); the spoke checks them again. Replies are `{ ok: true, data }` or `{ ok: false, error }`, the
// shape /api/git-ai answers, so the panels read both the same way.
//
// Add-on: the plugin's /host/spokes/<node>/review and /host/spokes/<node>/commit and the spoke agent's `review` and
// `commit` ops are the add-on change in docs/addon-patches/p-remotechg-1.patch. A plugin without them answers 404
// here, and the user is told to update the add-on.

import { createHash } from "node:crypto";
import { composeReviewPrompt, parseReviewNotes } from "./lane_review.ts";
import { FILE_MAX_ROWS, type LaneReviewResult, type ReviewFile, type ReviewFileStatus, type ReviewHunk, type ReviewRow, type ReviewRowKind } from "./lane_review_model.ts";
import { REVIEW_MAX_PARTS, REVIEW_PART_BYTES } from "./controller/changes.ts";
import { MESSAGE_MAX } from "./git_ai.ts";
import { asRecord, callPlugin, checkHub, labelOf, loadHub, pluginError, type PluginDeps } from "./remote_spokes.ts";
import { NODE_RE, TASK_RE } from "./renderer/remote_spokes_model.ts";

/** A follow-up's longest text (the hub plugin, the spoke and the controller prompt route all stop at 32,000). */
export const REMOTE_NOTES_MAX_CHARS = 32_000;
// Each above the plugin's own wait for the spoke (the patch: 90 s for a part, a status, a commit or a fix; 180 s for a
// draft, which waits on the spoke's model), so the plugin's refusal arrives rather than this side's timeout.
const PART_TIMEOUT_MS = 120_000;
const ACTION_TIMEOUT_MS = 120_000;
const LONG_TIMEOUT_MS = 240_000;
const FILES_MAX = 400;
export const OLD_ADDON = "This agent's Remote Agents add-on cannot do this yet. Update the add-on on this hub and on the agent's machine.";
export const WITHHELD_NOTE = "Withheld by the security scan: this file's lines are not shown.";

export interface RemoteChangesDeps extends PluginDeps {
  /** The fail-closed scanner for text of any size (dev.ts: scanAndDecideLarge on the KB scanner). A throw is a block. */
  scan(text: string): Promise<{ block: boolean; reason: string }>;
  /** The security log's recordBlock, for every withheld file or refused text. */
  record(b: { tool: string; severity?: string; findings?: string; reason: string }): void;
}

type Reply = { ok: true; data: unknown } | { ok: false; error: string };
const answer = (r: Reply): Response => Response.json(r, { headers: { "cache-control": "no-store" } });
const fail = (error: string): Response => answer({ ok: false, error });

async function safeScan(deps: RemoteChangesDeps, text: string): Promise<{ block: boolean; reason: string }> {
  try { return await deps.scan(text); } catch { return { block: true, reason: "the scanner did not answer" }; }
}

// ── the review's shape, checked ─────────────────────────────────────────────────────────────────────────────

const STATUSES: Record<ReviewFileStatus, true> = { modified: true, added: true, deleted: true, untracked: true };
const KINDS: Record<ReviewRowKind, true> = { ctx: true, add: true, del: true };
const str = (v: unknown, max: number): v is string => typeof v === "string" && v.length <= max;
const lineNo = (v: unknown): v is number | null => v === null || (typeof v === "number" && Number.isSafeInteger(v) && v > 0);

/** PURE: a LaneReviewResult rebuilt from what another machine sent, or null when anything in it is off-shape. Only
 *  the known fields are kept, each type and bound checked, so the renderer reads exactly what it reads locally. */
export function parseRemoteReview(raw: unknown): LaneReviewResult | null {
  const o = asRecord(raw);
  if (!o) return null;
  if (o.ok === false) return str(o.reason, 2000) ? { ok: false, reason: o.reason as string } : null;
  const r = asRecord(o.review);
  if (o.ok !== true || !r || !str(r.base, 64) || !/^([0-9a-f]{40,64})?$/.test(r.base as string) || !str(r.baseLabel, 400) || typeof r.truncated !== "boolean" || !Array.isArray(r.files) || r.files.length > FILES_MAX) return null;
  const files: ReviewFile[] = [];
  for (const fv of r.files as unknown[]) {
    const f = asRecord(fv);
    if (!f || !str(f.path, 4096) || !f.path || typeof f.status !== "string" || !Object.hasOwn(STATUSES, f.status) || !Array.isArray(f.hunks) || (f.note !== undefined && !str(f.note, 1000))) return null;
    const hunks: ReviewHunk[] = [];
    let rows = 0;
    for (const hv of f.hunks as unknown[]) {
      const h = asRecord(hv);
      if (!h || !str(h.header, 2000) || !Array.isArray(h.rows)) return null;
      const out: ReviewRow[] = [];
      for (const rv of h.rows as unknown[]) {
        const x = asRecord(rv);
        if (!x || typeof x.kind !== "string" || !Object.hasOwn(KINDS, x.kind) || !lineNo(x.old) || !lineNo(x.new) || !str(x.text, 1_000_000)) return null;
        if (++rows > FILE_MAX_ROWS + 100) return null;
        out.push({ kind: x.kind as ReviewRowKind, old: x.old as number | null, new: x.new as number | null, text: x.text as string });
      }
      hunks.push({ header: h.header as string, rows: out });
    }
    files.push({ path: f.path as string, status: f.status as ReviewFileStatus, hunks, ...(f.note !== undefined ? { note: f.note as string } : {}) });
  }
  return { ok: true, review: { base: r.base as string, baseLabel: r.baseLabel as string, files, truncated: r.truncated as boolean } };
}

/** PURE: one file as the scanner reads it: its name, then every hunk header and row. */
export function fileScanText(f: ReviewFile): string {
  return [f.path, f.note ?? "", ...f.hunks.flatMap((h) => [h.header, ...h.rows.map((r) => r.text)])].join("\n");
}

interface Part { snapshot: string; part: number; parts: number; size: number; sha256: string; chunk: Buffer }

/** PURE: one review part from the spoke, or null when off-shape. */
export function parsePart(raw: unknown, want: number): Part | null {
  const d = asRecord(raw);
  if (!d || typeof d.snapshot !== "string" || !/^[0-9a-f]{32}$/.test(d.snapshot) || d.part !== want || typeof d.parts !== "number" || !Number.isInteger(d.parts) || d.parts < 1 || d.parts > REVIEW_MAX_PARTS
    || typeof d.size !== "number" || !Number.isInteger(d.size) || d.size < 0 || d.size > REVIEW_PART_BYTES * REVIEW_MAX_PARTS
    || typeof d.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(d.sha256) || typeof d.chunk !== "string" || !/^[A-Za-z0-9+/]*={0,2}$/.test(d.chunk)) return null;
  const chunk = Buffer.from(d.chunk, "base64");
  return chunk.length <= REVIEW_PART_BYTES ? { snapshot: d.snapshot, part: want, parts: d.parts, size: d.size, sha256: d.sha256, chunk } : null;
}

/** The spoke's review of one task, joined, verified, parsed and scanned; a string is the refusal. */
export async function readRemoteReview(deps: RemoteChangesDeps, node: string, task: string, label: string): Promise<LaneReviewResult | string> {
  const chunks: Buffer[] = [];
  let first: Part | null = null;
  for (let part = 0; part < (first?.parts ?? 1); part++) {
    const body = first ? { task, snapshot: first.snapshot, part: String(part) } : { task };
    const r = await callPlugin(deps, "POST", `/host/spokes/${node}/review`, body, PART_TIMEOUT_MS);
    if (!r.ok) return r.error;
    if (r.status === 404) return OLD_ADDON;
    if (r.status !== 200) return pluginError(r);
    const p = parsePart(r.data, part);
    if (!p || (first && (p.snapshot !== first.snapshot || p.parts !== first.parts || p.size !== first.size || p.sha256 !== first.sha256))) return `${label} answered the changes in a shape this app does not read. Update the Remote Agents add-on there.`;
    first ??= p;
    chunks.push(p.chunk);
  }
  const bytes = Buffer.concat(chunks);
  if (!first || bytes.length !== first.size || createHash("sha256").update(bytes).digest("hex") !== first.sha256) return "The changes did not arrive whole (their checksum does not match). Press Reload to read them again.";
  let parsed: LaneReviewResult | null = null;
  try { parsed = parseRemoteReview(JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes))); } catch { parsed = null; }
  if (!parsed) return `${label} answered the changes in a shape this app does not read. Update the Remote Agents add-on there.`;
  if (!parsed.ok) return parsed;
  // Invariant 5: every line came from another machine and was written by an agent. Each file is scanned on its own,
  // so one flagged file does not hide the rest; a flagged file keeps its name (scanned with it) only when the name
  // alone passes.
  const files: ReviewFile[] = [];
  for (const f of parsed.review.files) {
    const v = await safeScan(deps, fileScanText(f));
    if (!v.block) { files.push(f); continue; }
    deps.record({ tool: "remote_review", severity: "high", reason: `Remote review file withheld (${label}): ${v.reason}`.slice(0, 200) });
    const name = await safeScan(deps, f.path);
    files.push({ path: name.block ? "(file name withheld)" : f.path, status: f.status, hunks: [], note: WITHHELD_NOTE });
  }
  return { ok: true, review: { ...parsed.review, files } };
}

// ── commit help, checked ────────────────────────────────────────────────────────────────────────────────────

/** PURE: the hook failure the spoke reports, rebuilt; null for none, undefined when off-shape. */
function failureOf(v: unknown): Record<string, unknown> | null | undefined {
  if (v === null) return null;
  const f = asRecord(v);
  if (!f || (f.hook !== "pre-commit" && f.hook !== "commit-msg") || !str(f.output, 20_000) || !str(f.message, MESSAGE_MAX) || typeof f.omittedLines !== "number" || typeof f.at !== "number") return undefined;
  return { hook: f.hook, output: f.output, omittedLines: f.omittedLines, message: f.message, at: f.at };
}

/** PURE: a commit outcome rebuilt, or undefined when off-shape. */
function outcomeOf(v: unknown): Record<string, unknown> | null | undefined {
  if (v === null) return null;
  const o = asRecord(v);
  if (!o) return undefined;
  if (str(o.head, 64) && o.refused === undefined) return /^[0-9a-f]{4,64}$/.test(o.head as string) ? { head: o.head } : undefined;
  const failure = failureOf(o.failure ?? null);
  if (!str(o.text, 2000) || failure === undefined || !["hook", "nothing-staged", "identity", "other", "not-approved"].includes(String(o.refused))) return undefined;
  return { refused: o.refused, text: o.text, failure };
}

/** PURE: the spoke's reply for one commit action, rebuilt to the fields the panel reads; null when off-shape. */
export function parseCommitReply(action: string, raw: unknown): Record<string, unknown> | null {
  const d = asRecord(raw);
  if (!d) return null;
  if (action === "status") {
    const c = asRecord(d.commit);
    const failure = failureOf(d.failure ?? null);
    const last = outcomeOf(c?.last ?? null);
    const files = Array.isArray(d.files) && d.files.length <= 200 && d.files.every((x) => str(x, 4096)) ? d.files as string[] : null;
    const hooks = Array.isArray(d.hooks) && d.hooks.length <= 10 && d.hooks.every((x) => str(x, 40) && /^[a-z-]+$/.test(x)) ? d.hooks as string[] : null;
    if (!str(d.branch, 400) || !files || typeof d.filesMore !== "number" || !hooks || failure === undefined || !c || last === undefined || (c.waiting !== null && !(typeof c.waiting === "string" && /^[0-9a-f]{32}$/.test(c.waiting as string)))) return null;
    return { branch: d.branch, files, filesMore: d.filesMore, failure, hooks, commit: { waiting: c.waiting, last } };
  }
  if (action === "draft") return str(d.message, MESSAGE_MAX) && typeof d.truncated === "boolean" && typeof d.cap === "number" ? { message: d.message, truncated: d.truncated, cap: d.cap } : null;
  if (action === "fix") return typeof d.queued === "number" && typeof d.duplicate === "boolean" ? { queued: d.queued, duplicate: d.duplicate } : null;
  if (typeof d.waiting === "string") {
    const hooks = Array.isArray(d.hooks) && d.hooks.every((x) => str(x, 40) && /^[a-z-]+$/.test(x)) ? d.hooks as string[] : null;
    return /^[0-9a-f]{32}$/.test(d.waiting as string) && hooks ? { waiting: d.waiting, hooks } : null;
  }
  return outcomeOf(d) ?? null;
}

/** PURE: the agent-written text in a commit reply, as the scanner reads it. */
function commitScanText(d: Record<string, unknown>): string {
  const f = asRecord(d.failure);
  const last = asRecord(asRecord(d.commit)?.last);
  const lf = asRecord(last?.failure);
  return [d.branch, ...(Array.isArray(d.files) ? d.files : []), d.message, d.text, f?.output, f?.message, last?.text, lf?.output, lf?.message].filter((x) => typeof x === "string").join("\n");
}

const COMMIT_ACTIONS: Record<string, { scope: "recall" | "drive"; timeout: number }> = {
  status: { scope: "recall", timeout: ACTION_TIMEOUT_MS },
  draft: { scope: "drive", timeout: LONG_TIMEOUT_MS },
  commit: { scope: "drive", timeout: LONG_TIMEOUT_MS },
  fix: { scope: "drive", timeout: ACTION_TIMEOUT_MS },
};

// ── the routes ──────────────────────────────────────────────────────────────────────────────────────────────

/** /api/remote-changes/*, or null for another path. The UI token already opened it. */
export async function handleRemoteChanges(req: Request, path: string, deps: RemoteChangesDeps): Promise<Response | null> {
  if (!path.startsWith("/api/remote-changes/")) return null;
  if (req.method !== "POST") return Response.json({ ok: false, error: "POST only" }, { status: 405 });
  const op = path.slice("/api/remote-changes/".length);
  if (op !== "review" && op !== "notes" && !(op in COMMIT_ACTIONS)) return Response.json({ ok: false, error: "unknown route" }, { status: 404 });
  let b: Record<string, unknown> | null = null;
  try { b = asRecord(await req.json()); } catch { b = null; }
  const node = typeof b?.node === "string" ? b.node : "";
  const task = typeof b?.task === "string" ? b.task : "";
  if (!b || !NODE_RE.test(node) || !TASK_RE.test(task)) return fail("malformed request");
  const allowed = op === "notes" ? ["node", "task", "notes"] : op === "commit" ? ["node", "task", "message"] : ["node", "task"];
  if (Object.keys(b).some((k) => !allowed.includes(k))) return fail("malformed request");

  const scope = op === "review" ? "recall" : op === "notes" ? "drive" : COMMIT_ACTIONS[op]!.scope;
  const hub = await loadHub(deps);
  const gate = checkHub(hub, node, scope);
  if (gate) return fail(gate);
  const label = labelOf(hub, node);

  if (op === "review") {
    const r = await readRemoteReview(deps, node, task, label);
    return typeof r === "string" ? fail(r) : answer({ ok: true, data: r });
  }

  if (op === "notes") {
    const parsed = parseReviewNotes(b.notes);
    if (!parsed.ok) return fail(parsed.reason);
    const text = composeReviewPrompt(parsed.notes);
    if (text.length > REMOTE_NOTES_MAX_CHARS) return fail(`These notes quote too many lines for one prompt to a remote agent (at most ${REMOTE_NOTES_MAX_CHARS.toLocaleString("en-US")} characters). Narrow some ranges or send fewer notes.`);
    const v = await safeScan(deps, text);
    if (v.block) {
      deps.record({ tool: "remote_review", severity: "high", reason: `Remote review notes blocked (${label}): ${v.reason}`.slice(0, 200) });
      return fail(`The notes were blocked by the security scan: ${v.reason}`.slice(0, 400));
    }
    const r = await callPlugin(deps, "POST", `/host/spokes/${node}/followup`, { task, text }, ACTION_TIMEOUT_MS);
    if (!r.ok) return fail(r.error);
    if (r.status !== 200) return fail(pluginError(r));
    return answer({ ok: true, data: { notes: parsed.notes.length } });
  }

  // Commit help: the spoke's own routes; the message is the user's, typed here, and goes nowhere else.
  const message = b.message;
  if (op === "commit" && (typeof message !== "string" || message.length > MESSAGE_MAX)) return fail(`Write a commit message of at most ${MESSAGE_MAX} characters.`);
  const spec = COMMIT_ACTIONS[op]!;
  const r = await callPlugin(deps, "POST", `/host/spokes/${node}/commit`, { task, action: op, ...(op === "commit" ? { message } : {}) }, spec.timeout);
  if (!r.ok) return fail(r.error);
  if (r.status === 404) return fail(OLD_ADDON);
  if (r.status !== 200) return fail(pluginError(r));
  const data = parseCommitReply(op, r.data);
  if (!data) return fail(`${label} answered in a shape this app does not read. Update the Remote Agents add-on there.`);
  const text = commitScanText(data);
  if (text) {
    const v = await safeScan(deps, text);
    if (v.block) {
      deps.record({ tool: "remote_commit", severity: "high", reason: `Remote commit details withheld (${label}): ${v.reason}`.slice(0, 200) });
      return fail(`What ${label} answered was withheld by the security scan (${v.reason}). Review it on that machine.`.slice(0, 400));
    }
  }
  return answer({ ok: true, data });
}
