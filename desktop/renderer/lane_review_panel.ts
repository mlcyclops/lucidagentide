// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/lane_review_panel.ts - P-DIFFNOTE.1 (ADR-0782): "Review changes" for a Fleet lane. The card's
// Changes button opens a dialog with what the lane changed (GET /api/fleet/review, rendered as hunks) and a notes
// list beside it. The footer's Commit button opens the commit panel (git_ai_panel.ts, ADR-0783) above the dialog.
//
//   gutter "+"   shows on a row under the pointer; press it for a one-line note, or drag from it for a range
//   Shift-drag   selects a range from any row without opening a box (Shift-click extends the selection); `c`
//                opens the note box on the selection
//   note box     Enter saves, Shift+Enter adds a line, Esc cancels
//   notes list   each note's `file:line` (click to jump to it), its text, Edit and Delete
//   Send         "Send N notes to agent": the engine composes ONE prompt (file, range, the exact rows quoted, the
//                note), scans it and stages it on the lane's queue. Notes are cleared only once the lane took it.
//   Commit       opens the commit panel anchored to itself. Esc closes the panel first (focus back on Commit), then
//                the dialog (focus back on the button that opened it).
//
// A selection never leaves its hunk and never covers more than NOTE_MAX_ROWS rows (lane_review_model.selectInHunk).
// Notes are kept per lane, so closing the dialog loses nothing; Reload re-finds each note's rows (findRows) and a note
// whose lines changed since keeps the quote the user saw. Every diff text goes in through esc().
// P-PERSIST.1 (ADR-0796): every change is saved in the renderer preference store (review_notes_store.ts), so the notes
// come back after the app restarts. A note read back that way must still match the diff when the dialog first loads
// it, or it is removed and the dialog says how many were. Sent notes are removed, and so are the notes of a lane the
// fleet no longer has (pruneLaneReviewNotes, from the Fleet poll once the engine brought its lanes back) and, at once,
// the notes of a lane the user removes (forgetLaneReviewNotes, ADR-0796 amendment).

import type { LucidBridge } from "./bridge.ts";
import { esc } from "./format.ts";
import { gitAiPanelOpen, openGitAiPanel } from "./git_ai_panel.ts";
import { icon } from "./icons.ts";
import { newStageId } from "./queue_model.ts";
import { showToast } from "./ui.ts";
import { uiPrefs } from "./ui_prefs.ts";
import { forgetLaneNotes, keepLiveLanes, parseReviewNotes, rematchNotes, REVIEW_NOTES_KEY, serializeReviewNotes, type HeldNote, type NoteAnchor } from "./review_notes_store.ts";
import { findRows, noteLocation, rangeLabel, selectInHunk, type LaneReviewView, type ReviewFile, type ReviewRow } from "../lane_review_model.ts";

export interface LaneReviewDeps {
  bridge: Pick<LucidBridge, "fleetReview" | "fleetReviewSend">;
  /** After the lane took the notes: bring its card up, where the staged turn runs. */
  revealLane(laneId: string): void;
}

type Anchor = NoteAnchor;
interface DraftNote extends HeldNote { id: string }
interface Selection extends Anchor { anchor: number }

/** Each lane's unsent notes (closing the dialog loses none), least recently changed lane first. */
const notesByLane = new Map<string, DraftNote[]>();
let noteSeq = 0;
/** This window changed the notes: what the engine's copy says when it answers no longer replaces them. */
let notesTouched = false;

/** P-PERSIST.1: read the saved notes back. Each comes back unanchored and `restored` until a diff matches it. */
function hydrateNotes(): void {
  notesByLane.clear();
  for (const [lane, list] of parseReviewNotes(uiPrefs.getItem(REVIEW_NOTES_KEY))) {
    notesByLane.set(lane, list.map((n) => ({ ...n, id: `n${++noteSeq}`, at: null, restored: true })));
  }
}

/** P-PERSIST.1: save every lane's notes (the lane `laneId` just changed moves to the newest place). */
function saveNotes(laneId?: string): void {
  notesTouched = true;
  if (laneId !== undefined) {
    const list = notesByLane.get(laneId);
    notesByLane.delete(laneId);
    if (list?.length) notesByLane.set(laneId, list);
  }
  const text = serializeReviewNotes(notesByLane);
  if (text === null) uiPrefs.removeItem(REVIEW_NOTES_KEY); else uiPrefs.setItem(REVIEW_NOTES_KEY, text);
}

/** P-PERSIST.1: the Fleet poll's lane ids once the engine brought its lanes back: notes of every other lane go. */
export function pruneLaneReviewNotes(liveLaneIds: readonly string[]): void {
  const live = cur ? [...liveLaneIds, cur.laneId] : liveLaneIds; // never under the open dialog
  if (keepLiveLanes(notesByLane, live)) saveNotes();
}

/** ADR-0796 amendment: a lane the user removed takes its unsent notes (and their quoted rows) with it, at once, in this
 *  window's store and the engine's settings file, whether or not the Fleet dock is open. */
export function forgetLaneReviewNotes(laneId: string): void {
  if (cur?.laneId === laneId) closeLaneReview();
  if (notesByLane.has(laneId)) { notesByLane.delete(laneId); saveNotes(); return; }
  // Not hydrated in this window (or already gone here): drop it from the stored text all the same.
  const text = forgetLaneNotes(uiPrefs.getItem(REVIEW_NOTES_KEY), laneId);
  if (text !== undefined) { if (text === null) uiPrefs.removeItem(REVIEW_NOTES_KEY); else uiPrefs.setItem(REVIEW_NOTES_KEY, text); }
}

interface Open {
  laneId: string;
  name: string;
  ov: HTMLElement;
  review: LaneReviewView | null;
  sel: Selection | null;
  drag: { plus: boolean } | null;
  /** The open note box: a new note on `sel`, or the note being edited in the list. */
  box: { kind: "new"; at: Anchor } | { kind: "edit"; id: string } | null;
  sending: boolean;
  stage: { sig: string; id: string } | null;
  /** The last press began on the backdrop: only then does its click close the dialog (a drag that ends out
   *  there clicks the overlay too). */
  downBackdrop: boolean;
  /** What had focus when the dialog opened (the card's Changes button): closing hands focus back to it. */
  opener: HTMLElement | null;
}

let deps: LaneReviewDeps | null = null;
let cur: Open | null = null;

export function initLaneReview(d: LaneReviewDeps): void {
  deps = d;
  hydrateNotes(); // the local mirror, at once
  // The engine's copy wins (a launch on a new port has an empty mirror) unless this window changed the notes since.
  void uiPrefs.ready.then((changed) => { if (changed && !notesTouched && !cur) hydrateNotes(); });
}

const notesOf = (laneId: string): DraftNote[] => {
  let list = notesByLane.get(laneId);
  if (!list) { list = []; notesByLane.set(laneId, list); }
  return list;
};

const plural = (n: number, one: string): string => `${n} ${one}${n === 1 ? "" : "s"}`;

/** Open the review of lane `laneId` (named `name` in the dialog). A second open of the same lane focuses it. */
export function openLaneReview(laneId: string, name: string): void {
  if (!deps) return;
  if (cur?.laneId === laneId) { focusPanel(); return; }
  const opener = document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null;
  if (cur) closeLaneReview();
  const ov = document.createElement("div");
  ov.className = "modal-ov dnr-ov";
  ov.setAttribute("data-dnr", "");
  ov.innerHTML = `<div class="dnr-panel" role="dialog" aria-modal="true" aria-label="Review changes" tabindex="-1">
    <div class="dnr-head">
      <span class="dnr-title">Review changes</span>
      <span class="dnr-lane" title="${esc(name)}">${esc(name)}</span>
      <button class="dnr-icon-btn" type="button" data-dnr-reload aria-label="Reload the changes" data-tip="Reload|Read the agent's changes again. Your notes stay.">${icon("refresh", 13)}</button>
      <button class="dnr-icon-btn" type="button" data-dnr-close aria-label="Close the review" data-tip="Close|Your notes stay until you send them.">${icon("close", 13)}</button>
    </div>
    <div class="dnr-base" data-dnr-base>Reading the agent's changes...</div>
    <div class="dnr-body">
      <div class="dnr-diff" data-dnr-diff></div>
      <aside class="dnr-side">
        <div class="dnr-side-h">Notes</div>
        <p class="dnr-hint">Hover a line and press + for a note, or drag from + over more lines. Shift-drag selects lines; press C to write a note on them.</p>
        <ol class="dnr-notes" data-dnr-notes></ol>
      </aside>
    </div>
    <div class="dnr-foot">
      <span class="dnr-msg" data-dnr-msg></span>
      <button class="btn-mini dnr-commit" type="button" data-dnr-commit aria-haspopup="dialog" aria-expanded="false" data-tip="Commit|Opens the commit panel: commit this agent's staged files, or draft the message with AI">${icon("git", 11)} Commit</button>
      <button class="btn-mini ok dnr-send" type="button" data-dnr-send disabled>Send 0 notes to agent</button>
    </div>
  </div>`;
  cur = { laneId, name, ov, review: null, sel: null, drag: null, box: null, sending: false, stage: null, downBackdrop: false, opener };
  ov.addEventListener("click", onClick);
  ov.addEventListener("pointerdown", onPointerDown);
  // A note drag (begun on pointerdown, which fires first) must not also drag out a text selection.
  ov.addEventListener("mousedown", (e) => { if (cur?.drag) e.preventDefault(); });
  ov.addEventListener("input", onInput);
  window.addEventListener("keydown", onKey, true);
  document.body.appendChild(ov);
  paintNotes();
  focusPanel();
  void load();
}

export function closeLaneReview(): void {
  if (!cur) return;
  window.removeEventListener("keydown", onKey, true);
  window.removeEventListener("pointermove", onPointerMove, true);
  window.removeEventListener("pointerup", onPointerUp, true);
  cur.ov.remove();
  const back = cur.opener;
  cur = null;
  if (back?.isConnected) back.focus({ preventScroll: true });
}

const q = <T extends Element = HTMLElement>(sel: string): T | null => (cur ? cur.ov.querySelector(sel) as T | null : null);

function focusPanel(): void { q(".dnr-panel")?.focus({ preventScroll: true }); }

function setMsg(text: string, tone: "" | "warn" | "ok" = ""): void {
  const m = q("[data-dnr-msg]");
  if (!m) return;
  m.textContent = text;
  m.title = text;
  m.dataset.tone = tone;
}

// ---------------------------------------------------------------- loading and painting the diff

async function load(): Promise<void> {
  if (!cur || !deps) return;
  const me = cur;
  const diff = q("[data-dnr-diff]");
  const base = q("[data-dnr-base]");
  if (base) base.textContent = "Reading the agent's changes...";
  const r = await deps.bridge.fleetReview(me.laneId).catch(() => null);
  if (cur !== me || !diff || !base) return;
  me.sel = null;
  me.box = me.box?.kind === "edit" ? me.box : null;
  if (!r) { me.review = null; base.textContent = "The engine did not answer. Press Reload to try again."; diff.innerHTML = ""; return; }
  if (!r.ok) { me.review = null; base.textContent = r.reason; base.title = r.reason; diff.innerHTML = ""; return; }
  me.review = r.review;
  const changed = r.review.files.length;
  const line = `${plural(changed, "file")}: ${r.review.baseLabel}${r.review.truncated ? ". The diff is long; only its first part is shown." : "."}`;
  base.textContent = line;
  base.title = line;
  // P-PERSIST.1: a note read back after a restart whose lines are gone is removed, and the dialog says so.
  const removed = rematchNotes(r.review.files, notesOf(me.laneId), r.review.truncated);
  if (removed) {
    const box = me.box;
    if (box?.kind === "edit" && !notesOf(me.laneId).some((n) => n.id === box.id)) me.box = null;
    saveNotes(me.laneId);
    setMsg(removed === 1 ? "1 note no longer matches the changes and was removed." : `${removed} notes no longer match the changes and were removed.`, "warn");
  }
  diff.innerHTML = changed ? r.review.files.map(fileHtml).join("") : `<p class="dnr-empty">This agent has not changed anything yet.</p>`;
  paintMarks();
  paintNotes();
}

function counts(f: ReviewFile): string {
  let add = 0, del = 0;
  for (const h of f.hunks) for (const r of h.rows) { if (r.kind === "add") add++; else if (r.kind === "del") del++; }
  return `+${add} -${del}`;
}

function fileHtml(f: ReviewFile, fi: number): string {
  const hunks = f.hunks.map((h, hi) => `<div class="dnr-hunk" data-f="${fi}" data-h="${hi}">
      <div class="dnr-hh">${esc(h.header)}</div>${h.rows.map((r, ri) => rowHtml(r, ri)).join("")}</div>`).join("");
  return `<section class="dnr-file" data-f="${fi}">
    <div class="dnr-file-h"><span class="dnr-path" title="${esc(f.path)}">${esc(f.path)}</span><span class="dnr-st" data-st="${f.status}">${f.status}</span><span class="dnr-count">${counts(f)}</span></div>
    ${f.note ? `<p class="dnr-file-note">${esc(f.note)}</p>` : ""}${hunks}
  </section>`;
}

function rowHtml(r: ReviewRow, ri: number): string {
  const mark = r.kind === "add" ? "+" : r.kind === "del" ? "-" : " ";
  // S12 (review of #868): the gutter "+" is reachable by keyboard. Roving tab stop: Tab reaches each hunk's first "+",
  // Up and Down move between lines (onKey), Enter notes the line, Shift+Enter extends the selection to it.
  return `<div class="dnr-row" data-kind="${r.kind}" data-r="${ri}"><button class="dnr-plus" type="button" tabindex="${ri === 0 ? "0" : "-1"}" data-dnr-plus aria-label="Add a note on this line">+</button><span class="dnr-no">${r.old ?? ""}</span><span class="dnr-no">${r.new ?? ""}</span><span class="dnr-code">${mark}${esc(r.text)}</span></div>`;
}

const hunkEl = (file: number, hunk: number): HTMLElement | null => q(`.dnr-hunk[data-f="${file}"][data-h="${hunk}"]`);
const rowEls = (file: number, hunk: number): HTMLElement[] => [...(hunkEl(file, hunk)?.querySelectorAll<HTMLElement>(":scope > .dnr-row") ?? [])];

/** The selection highlight and the noted rows' accent, painted from the model. */
function paintMarks(): void {
  if (!cur) return;
  for (const e of cur.ov.querySelectorAll(".dnr-row.sel, .dnr-row.noted")) e.classList.remove("sel", "noted");
  for (const n of notesOf(cur.laneId)) {
    if (!n.at) continue;
    rowEls(n.at.file, n.at.hunk).slice(n.at.from, n.at.to + 1).forEach((e) => e.classList.add("noted"));
  }
  const s = cur.sel;
  if (s) rowEls(s.file, s.hunk).slice(s.from, s.to + 1).forEach((e) => e.classList.add("sel"));
}

function rowsAt(at: Anchor): ReviewRow[] {
  return cur?.review?.files[at.file]?.hunks[at.hunk]?.rows.slice(at.from, at.to + 1) ?? [];
}

// ---------------------------------------------------------------- the notes list

function paintNotes(): void {
  if (!cur) return;
  const list = q("[data-dnr-notes]");
  const notes = notesOf(cur.laneId);
  const editing = cur.box?.kind === "edit" ? cur.box.id : null;
  // A repaint while a note is being edited keeps what was typed so far.
  const typed = editing ? q<HTMLTextAreaElement>(`.dnr-note[data-note="${CSS.escape(editing)}"] [data-dnr-input]`)?.value : undefined;
  if (list) {
    list.innerHTML = notes.length ? notes.map((n) => {
      const loc = noteLocation(n.path, n.rows);
      const body = n.id === editing
        ? `<textarea class="dnr-input" data-dnr-input rows="3" aria-label="Edit the note">${esc(n.text)}</textarea>`
        : `<p class="dnr-note-text">${esc(n.text)}</p>`;
      return `<li class="dnr-note" data-note="${esc(n.id)}">
        <button class="dnr-note-loc" type="button" data-dnr-goto title="${esc(`${n.path}, ${rangeLabel(n.rows)}`)}">${esc(loc)}</button>
        ${n.at || !cur?.review ? "" : `<p class="dnr-note-stale">These lines changed since. The note quotes them as you saw them.</p>`}
        ${body}
        <div class="dnr-note-act">
          <button class="btn-mini" type="button" data-dnr-edit${cur?.sending ? " disabled" : ""}>${n.id === editing ? "Save" : "Edit"}</button>
          <button class="btn-mini" type="button" data-dnr-del${cur?.sending ? " disabled" : ""}>Delete</button>
        </div>
      </li>`;
    }).join("") : `<li class="dnr-none">No notes yet.</li>`;
  }
  const send = q<HTMLButtonElement>("[data-dnr-send]");
  if (send) {
    send.textContent = cur.sending ? "Sending..." : `Send ${plural(notes.length, "note")} to agent`;
    send.disabled = cur.sending || !notes.length || cur.box !== null;
  }
  if (editing) {
    const ta = q<HTMLTextAreaElement>(`.dnr-note[data-note="${CSS.escape(editing)}"] [data-dnr-input]`);
    if (ta && typed !== undefined) ta.value = typed;
    if (ta && document.activeElement !== ta) { ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); }
  }
}

// ---------------------------------------------------------------- the note box

function openBox(): void {
  if (!cur?.sel || cur.box) return;
  const at: Anchor = { file: cur.sel.file, hunk: cur.sel.hunk, from: cur.sel.from, to: cur.sel.to };
  const rows = rowEls(at.file, at.hunk);
  const last = rows[at.to];
  const f = cur.review?.files[at.file];
  if (!last || !f) return;
  cur.box = { kind: "new", at };
  const box = document.createElement("div");
  box.className = "dnr-box";
  box.setAttribute("data-dnr-box", "");
  box.innerHTML = `<div class="dnr-box-h" title="${esc(f.path)}">${esc(noteLocation(f.path, rowsAt(at)))}</div>
    <textarea class="dnr-input" data-dnr-input rows="3" aria-label="Note for the agent" placeholder="Note for the agent. Enter saves, Shift+Enter adds a line, Esc cancels."></textarea>
    <div class="dnr-box-act"><button class="btn-mini" type="button" data-dnr-cancel>Cancel</button><button class="btn-mini ok" type="button" data-dnr-save>Save note</button></div>`;
  last.after(box);
  paintNotes();
  (box.querySelector("[data-dnr-input]") as HTMLTextAreaElement | null)?.focus();
}

function closeBox(): void {
  if (!cur) return;
  q("[data-dnr-box]")?.remove();
  cur.box = null;
  paintNotes();
  focusPanel();
}

function saveBox(): void {
  if (!cur?.box) return;
  if (cur.box.kind === "edit") { saveEdit(); return; }
  const ta = q<HTMLTextAreaElement>("[data-dnr-box] [data-dnr-input]");
  const text = ta?.value.trim() ?? "";
  if (!text) { setMsg("Write the note first, or press Esc to cancel.", "warn"); return; }
  const at = cur.box.at;
  const path = cur.review?.files[at.file]?.path ?? "";
  notesOf(cur.laneId).push({ id: `n${++noteSeq}`, path, rows: rowsAt(at), text, at, restored: false });
  saveNotes(cur.laneId);
  cur.sel = null;
  setMsg("");
  closeBox();
  paintMarks();
}

function saveEdit(): void {
  if (cur?.box?.kind !== "edit") return;
  const id = cur.box.id;
  const ta = q<HTMLTextAreaElement>(`.dnr-note[data-note="${CSS.escape(id)}"] [data-dnr-input]`);
  const text = ta?.value.trim() ?? "";
  if (!text) { setMsg("A note cannot be empty. Delete it instead.", "warn"); return; }
  const n = notesOf(cur.laneId).find((x) => x.id === id);
  if (n) { n.text = text; saveNotes(cur.laneId); }
  cur.box = null;
  setMsg("");
  paintNotes();
  focusPanel();
}

// ---------------------------------------------------------------- input

function onKey(e: KeyboardEvent): void {
  if (!cur) return;
  // The commit panel sits above the dialog: Esc closes it alone (its own handler), and typing in it is not a shortcut here.
  if (gitAiPanelOpen() && (e.key === "Escape" || !cur.ov.contains(e.target as Node))) return;
  // The dialog is aria-modal: Tab and Shift+Tab wrap at its ends instead of walking out to the page behind it
  // (review of #868, D3). Inside, the browser's own order stands.
  if (e.key === "Tab" && !e.ctrlKey && !e.altKey && !e.metaKey) {
    const stops = [...cur.ov.querySelectorAll<HTMLElement>("button:not([disabled]):not([tabindex=\"-1\"]), a[href], input:not([disabled]), textarea:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex=\"-1\"]):not(button)")]
      .filter((x) => x.getClientRects().length > 0);
    const at = stops.indexOf(document.activeElement as HTMLElement);
    if (stops.length && (at < 0 || (e.shiftKey ? at === 0 : at === stops.length - 1))) {
      e.preventDefault(); e.stopPropagation();
      stops[e.shiftKey ? stops.length - 1 : 0]?.focus();
    }
    return;
  }
  const t = e.target as HTMLElement | null;
  const inBox = !!t?.matches?.("[data-dnr-input]") && cur.ov.contains(t);
  if (inBox) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) { e.preventDefault(); e.stopPropagation(); saveBox(); }
    else if (e.key === "Escape") {
      e.preventDefault(); e.stopPropagation();
      if (cur.box?.kind === "edit") { cur.box = null; paintNotes(); focusPanel(); } else closeBox();
    }
    return;
  }
  if (e.key === "Escape") {
    e.preventDefault(); e.stopPropagation();
    if (cur.sel) { cur.sel = null; paintMarks(); } else closeLaneReview();
    return;
  }
  if ((e.key === "ArrowDown" || e.key === "ArrowUp") && t instanceof HTMLButtonElement && t.matches("[data-dnr-plus]") && cur.ov.contains(t)) {
    const all = [...cur.ov.querySelectorAll<HTMLButtonElement>("[data-dnr-plus]")];
    const next = all[all.indexOf(t) + (e.key === "ArrowDown" ? 1 : -1)];
    if (!next) return;
    e.preventDefault(); e.stopPropagation();
    t.setAttribute("tabindex", t.closest(".dnr-row")?.getAttribute("data-r") === "0" ? "0" : "-1");
    next.setAttribute("tabindex", "0");
    next.focus();
    next.scrollIntoView({ block: "nearest" });
    return;
  }
  if ((e.key === "c" || e.key === "C") && !e.ctrlKey && !e.metaKey && !e.altKey && cur.sel && !cur.box) {
    e.preventDefault(); e.stopPropagation();
    openBox();
  }
}

function onInput(e: Event): void {
  const t = e.target;
  if (t instanceof HTMLTextAreaElement && t.matches("[data-dnr-input]")) {
    t.style.height = "";
    t.style.height = `${Math.min(t.scrollHeight + 2, 220)}px`;
  }
}

/** The row under a pointer event and its place, or null. */
function rowAt(target: EventTarget | null): { file: number; hunk: number; row: number; el: HTMLElement } | null {
  const row = (target as HTMLElement | null)?.closest?.(".dnr-row") as HTMLElement | null;
  const hunk = row?.parentElement;
  if (!row || !hunk?.matches(".dnr-hunk")) return null;
  return { file: Number(hunk.dataset.f), hunk: Number(hunk.dataset.h), row: Number(row.dataset.r), el: row };
}

function onPointerDown(e: PointerEvent): void {
  if (!cur) return;
  cur.downBackdrop = e.target === cur.ov;
  if (e.button !== 0 || cur.box?.kind === "new") return;
  const hit = rowAt(e.target);
  if (!hit) return;
  const plus = !!(e.target as HTMLElement).closest("[data-dnr-plus]");
  const keep = e.shiftKey && cur.sel && cur.sel.file === hit.file && cur.sel.hunk === hit.hunk;
  const anchor = keep ? cur.sel!.anchor : hit.row;
  const len = rowEls(hit.file, hit.hunk).length;
  const r = selectInHunk(len, anchor, hit.row);
  cur.sel = { file: hit.file, hunk: hit.hunk, from: r.from, to: r.to, anchor };
  paintMarks();
  if (!plus && !e.shiftKey) return; // a plain press picks the line and leaves text selection alone
  e.preventDefault();
  focusPanel();
  cur.drag = { plus };
  window.addEventListener("pointermove", onPointerMove, true);
  window.addEventListener("pointerup", onPointerUp, true);
}

function onPointerMove(e: PointerEvent): void {
  if (!cur?.drag || !cur.sel) return;
  const s = cur.sel;
  const rows = rowEls(s.file, s.hunk);
  const hit = rowAt(document.elementFromPoint(e.clientX, e.clientY));
  let focus = s.anchor === s.from ? s.to : s.from;
  let beyond: -1 | 0 | 1 = 0;
  if (hit && hit.file === s.file && hit.hunk === s.hunk) focus = hit.row;
  else {
    const box = hunkEl(s.file, s.hunk)?.getBoundingClientRect();
    if (!box) return;
    if (e.clientY > box.bottom) beyond = 1;
    else if (e.clientY < box.top) beyond = -1;
    else if (!hit) return;
    else beyond = hit.file > s.file || (hit.file === s.file && hit.hunk > s.hunk) ? 1 : -1;
  }
  const r = selectInHunk(rows.length, s.anchor, focus, beyond);
  if (r.from === s.from && r.to === s.to) return;
  cur.sel = { ...s, from: r.from, to: r.to };
  paintMarks();
}

function onPointerUp(): void {
  window.removeEventListener("pointermove", onPointerMove, true);
  window.removeEventListener("pointerup", onPointerUp, true);
  if (!cur?.drag) return;
  const plus = cur.drag.plus;
  cur.drag = null;
  if (plus) openBox();
}

function onClick(e: MouseEvent): void {
  if (!cur) return;
  const t = e.target as HTMLElement;
  if (t === cur.ov) { if (cur.downBackdrop) closeLaneReview(); return; } // the backdrop
  if (t.closest("[data-dnr-close]")) { closeLaneReview(); return; }
  if (t.closest("[data-dnr-reload]")) { void load(); return; }
  if (t.closest("[data-dnr-save]")) { saveBox(); return; }
  if (t.closest("[data-dnr-cancel]")) { closeBox(); return; }
  if (t.closest("[data-dnr-send]")) { void send(); return; }
  const plus = t.closest("[data-dnr-plus]") as HTMLElement | null;
  if (plus) {
    // A pointer press selected the line (and its release opened the box); a keyboard press (detail 0) does both here.
    if (e.detail !== 0 || cur.box) return;
    const hit = rowAt(plus);
    if (!hit) return;
    const keep = e.shiftKey && cur.sel && cur.sel.file === hit.file && cur.sel.hunk === hit.hunk;
    const anchor = keep ? cur.sel!.anchor : hit.row;
    const r = selectInHunk(rowEls(hit.file, hit.hunk).length, anchor, hit.row);
    cur.sel = { file: hit.file, hunk: hit.hunk, from: r.from, to: r.to, anchor };
    paintMarks();
    if (!e.shiftKey) openBox(); // Shift+Enter only extends; C (or Enter without Shift) opens the box
    return;
  }
  const commit = t.closest("[data-dnr-commit]") as HTMLElement | null;
  if (commit) { openGitAiPanel(commit, { id: cur.laneId, name: cur.name }); return; }
  const item = t.closest(".dnr-note") as HTMLElement | null;
  const id = item?.dataset.note;
  if (!id) return;
  const notes = notesOf(cur.laneId);
  const n = notes.find((x) => x.id === id);
  if (!n) return;
  // Review of #868 (item 6): the notes in flight are the ones the lane gets. An edit or a delete made meanwhile would be
  // dropped (the sent notes are removed on success), so both wait for the send to finish (the buttons are disabled).
  if (cur.sending && t.closest("[data-dnr-del], [data-dnr-edit]")) return;
  if (t.closest("[data-dnr-del]")) {
    notes.splice(notes.indexOf(n), 1);
    saveNotes(cur.laneId);
    if (cur.box?.kind === "edit" && cur.box.id === id) cur.box = null;
    paintNotes(); paintMarks();
    return;
  }
  if (t.closest("[data-dnr-edit]")) {
    if (cur.box?.kind === "edit" && cur.box.id === id) { saveEdit(); return; }
    if (cur.box) { setMsg("Save or cancel the open note first.", "warn"); return; }
    cur.box = { kind: "edit", id };
    paintNotes();
    return;
  }
  if (t.closest("[data-dnr-goto]")) {
    if (!n.at) { setMsg("Those lines are no longer in the diff. The note keeps the quote you saw.", "warn"); return; }
    rowEls(n.at.file, n.at.hunk)[n.at.from]?.scrollIntoView({ block: "center", behavior: "smooth" });
    if (!cur.box) { cur.sel = { ...n.at, anchor: n.at.from }; paintMarks(); }
  }
}

// ---------------------------------------------------------------- send

async function send(): Promise<void> {
  if (!cur || !deps || cur.sending || cur.box) return;
  const me = cur;
  const notes = notesOf(me.laneId).slice();
  if (!notes.length) return;
  const payload = notes.map((n) => ({ path: n.path, rows: n.rows, text: n.text }));
  // One stage id per batch: a retry of the same notes stages once, an edited batch is a new prompt.
  const sig = JSON.stringify(payload);
  const stage = me.stage?.sig === sig ? me.stage : { sig, id: newStageId() };
  me.stage = stage;
  me.sending = true;
  setMsg("");
  paintNotes();
  const r = await deps.bridge.fleetReviewSend(me.laneId, payload, stage.id).catch(() => null);
  me.sending = false;
  if (!r?.ok) {
    if (cur === me) {
      paintNotes();
      setMsg(r?.reason
        ? `Not sent: ${r.reason.replace(/[.!]?\s*$/, ".")} Your notes are kept.`
        : "Not sent: the engine did not answer in time. Your notes are kept; press Send again and they are sent once.", "warn");
    }
    return;
  }
  // The lane took the prompt: only now do the notes go.
  const list = notesOf(me.laneId);
  for (const n of notes) { const i = list.indexOf(n); if (i >= 0) list.splice(i, 1); }
  saveNotes(me.laneId); // an emptied lane leaves the store
  me.stage = null;
  if (cur === me) closeLaneReview();
  showToast({
    tone: "ok",
    title: `Sent ${plural(notes.length, "note")} to ${me.name}`,
    desc: "They went as one prompt on the agent's queue and run when it is free.",
    timeout: 6000,
  });
  deps.revealLane(me.laneId);
}
