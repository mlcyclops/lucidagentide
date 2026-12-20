// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/git_ai_panel.ts - P-GITAI.1 (ADR-0783): the commit panel the Commit button in an agent's Review
// changes dialog opens (the card's Changes button opens that dialog). Opened from the dialog, popover() lifts the
// panel one layer above it (popoverLayer, ADR-0632); Esc closes the panel first and hands focus back to Commit.
// Commit the agent's staged changes with a message the user writes or drafts with AI (the draft only fills the box).
// A commit a hook rejects shows the hook's output. Under a managed policy that requires exec isolation the engine
// refuses Commit (ADR-0783 amendment) and the panel says why before the press. The engine does the work
// (desktop/git_ai.ts, POST /api/git-ai/*); this module only draws and asks.

import { authHeaders } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { popover } from "./ui.ts";
import type { CommitFailureKind, FailureView, StatusView } from "../git_ai.ts";

type Reply<T> = { ok: true; data: T } | { ok: false; error: string };
type CommitData = { head: string; note?: string } | { refused: CommitFailureKind; text: string; failure: FailureView | null };
type Tone = "ok" | "bad" | "busy";

const NO_ANSWER = "The engine did not answer. Try again in a moment.";

async function call<T>(action: string, body: Record<string, unknown>): Promise<Reply<T>> {
  try {
    const res = await fetch(`/api/git-ai/${action}`, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
    const j = await res.json() as { ok?: unknown; data?: unknown; error?: unknown } | null;
    if (j?.ok === true && j.data != null) return { ok: true, data: j.data as T };
    return { ok: false, error: typeof j?.error === "string" && j.error ? j.error : NO_ANSWER };
  } catch { return { ok: false, error: NO_ANSWER }; }
}

/** PURE: the staged-files line. */
export function stagedLine(files: number): string {
  if (files === 0) return "Nothing is staged. Stage the files to commit first.";
  return files === 1 ? "1 staged file" : `${files} staged files`;
}

/** PURE: which of the repository's own hooks Commit runs, said before the press (ADR-0783 amendment): an agent can
 *  write those hooks, so running them is the user's visible choice. */
export function hooksLine(hooks: readonly string[]): string {
  return hooks.length ? `Runs this repository's hooks: ${hooks.join(", ")}.` : "This repository has no commit hooks to run.";
}

/** PURE: the note after a draft. */
export function draftNote(truncated: boolean, cap: number): string {
  return truncated
    ? `Drafted from the first ${cap.toLocaleString("en-US")} characters of the diff. Read it before you commit.`
    : "Drafted from the staged diff. Read it before you commit.";
}

const PANEL = (laneId: string): string => `<div class="gitai" data-gitai="${esc(laneId)}">
  <div class="cfg-sec">
    <div class="cfg-lbl"><span>Commit</span><span class="cur gitai-branch" data-gitai-branch></span></div>
    <p class="gitai-text" data-gitai-staged>Reading the staged files\u2026</p>
    <ul class="gitai-files" data-gitai-files hidden></ul>
    <p class="gitai-text" data-gitai-hooks hidden></p>
    <p class="gitai-text" data-gitai-blocked data-tone="bad" hidden></p>
    <textarea class="gitai-msg" data-gitai-msg rows="4" maxlength="4000" spellcheck="true" placeholder="Commit message" aria-label="Commit message"></textarea>
    <div class="gitai-acts">
      <button class="btn-mini" type="button" data-gitai-draft data-tip="Draft with AI|Write a message from the staged diff. It only fills the box; nothing is committed.">${icon("sparkle", 11)} Draft with AI</button>
      <button class="btn-mini ok" type="button" data-gitai-commit data-tip="Commit|Commit the staged files with this message. This repository's own hooks run first.">${icon("check", 11)} Commit</button>
    </div>
    <p class="gitai-text" data-gitai-note role="status" hidden></p>
  </div>
  <div class="cfg-sec" data-gitai-fail hidden>
    <div class="cfg-lbl"><span data-gitai-fail-title>Hook output</span></div>
    <pre class="gitai-out" data-gitai-out></pre>
  </div>
</div>`;

let openPanel: { close(): void } | null = null;

/** Whether the commit panel is open. A host with its own Esc handler (the Review changes dialog) leaves every key to
 *  the panel meanwhile, so one Esc closes the panel only and typing in it never triggers the host's shortcuts. */
export function gitAiPanelOpen(): boolean { return openPanel !== null; }

/** Open the commit panel for one agent, anchored to the button that opened it. A second press closes it (one panel at
 *  a time, like any menu). */
export function openGitAiPanel(anchor: HTMLElement, lane: { id: string; name: string }): void {
  const wasHere = openPanel !== null && anchor.dataset.gitaiOpen === "1";
  openPanel?.close();
  if (wasHere) return;
  anchor.dataset.gitaiOpen = "1";
  anchor.setAttribute("aria-expanded", "true");
  const pop = popover(anchor, PANEL(lane.id), () => {
    delete anchor.dataset.gitaiOpen;
    anchor.setAttribute("aria-expanded", "false");
    if (openPanel === pop) openPanel = null;
    // Esc closes with focus inside the panel: hand it back to the opener. An outside press moves focus itself.
    if (pop.node.contains(document.activeElement) && anchor.isConnected) anchor.focus({ preventScroll: true });
  });
  openPanel = pop;
  const root = pop.node;
  const q = <T extends HTMLElement>(sel: string): T => root.querySelector(sel) as T;
  const msg = q<HTMLTextAreaElement>("[data-gitai-msg]");
  const buttons = [...root.querySelectorAll<HTMLButtonElement>("button")];
  const say = (sel: string, text: string, tone: Tone): void => {
    const n = q<HTMLElement>(sel);
    n.textContent = text;
    n.dataset.tone = tone;
    n.hidden = !text;
  };
  // With nothing staged, Draft and Commit cannot succeed: they stay disabled and the staged line says why. Under a
  // policy that refuses Commit (ADR-0783 amendment), Commit stays disabled and the panel says why; Draft still works.
  let nothingStaged = false;
  let commitBlocked = false;
  const syncActs = (): void => {
    q<HTMLButtonElement>("[data-gitai-draft]").disabled = nothingStaged;
    q<HTMLButtonElement>("[data-gitai-commit]").disabled = nothingStaged || commitBlocked;
  };
  const busy = (on: boolean): void => { for (const b of buttons) b.disabled = on; if (!on) syncActs(); };
  const showFailure = (f: FailureView | null): void => {
    q<HTMLElement>("[data-gitai-fail]").hidden = !f;
    if (!f) return;
    q<HTMLElement>("[data-gitai-fail-title]").textContent = `${f.hook} hook output`;
    q<HTMLElement>("[data-gitai-out]").textContent = (f.omittedLines ? `[${f.omittedLines} earlier lines not shown]\n` : "") + f.output;
  };
  const paintStatus = (s: StatusView): void => {
    q<HTMLElement>("[data-gitai-branch]").textContent = s.branch;
    q<HTMLElement>("[data-gitai-staged]").textContent = stagedLine(s.files.length + s.filesMore);
    nothingStaged = s.files.length + s.filesMore === 0;
    commitBlocked = s.commitBlocked !== null;
    say("[data-gitai-blocked]", s.commitBlocked ?? "", "bad");
    syncActs();
    const list = q<HTMLElement>("[data-gitai-files]");
    list.innerHTML = s.files.map((f) => `<li data-tip="${esc(tipValue(f))}">${esc(f)}</li>`).join("") + (s.filesMore ? `<li>and ${s.filesMore} more</li>` : "");
    list.hidden = !s.files.length;
    const hooks = q<HTMLElement>("[data-gitai-hooks]");
    hooks.textContent = hooksLine(s.hooks);
    hooks.hidden = false;
    showFailure(s.failure);
    if (s.failure && !msg.value) msg.value = s.failure.message;
    pop.reposition();
  };
  const refresh = async (): Promise<void> => {
    const s = await call<StatusView>("status", { laneId: lane.id });
    if (!root.isConnected) return;
    if (s.ok) paintStatus(s.data);
    else say("[data-gitai-staged]", s.error, "bad");
  };

  void refresh();

  root.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.closest("[data-gitai-draft]")) {
      busy(true);
      say("[data-gitai-note]", "Drafting from the staged diff\u2026", "busy");
      void call<{ message: string; truncated: boolean; cap: number }>("draft", { laneId: lane.id }).then((r) => {
        busy(false);
        if (!r.ok) { say("[data-gitai-note]", r.error, "bad"); return; }
        msg.value = r.data.message;
        msg.dispatchEvent(new Event("input", { bubbles: true }));
        say("[data-gitai-note]", draftNote(r.data.truncated, r.data.cap), "ok");
        msg.focus();
      });
      return;
    }
    if (t.closest("[data-gitai-commit]")) {
      busy(true);
      say("[data-gitai-note]", "Committing. Your hooks run first\u2026", "busy");
      void call<CommitData>("commit", { laneId: lane.id, message: msg.value }).then(async (r) => {
        busy(false);
        if (!r.ok) { say("[data-gitai-note]", r.error, "bad"); return; }
        if ("head" in r.data) { msg.value = ""; say("[data-gitai-note]", r.data.head ? `Committed ${r.data.head}.` : (r.data.note ?? "Committed."), "ok"); }
        else { say("[data-gitai-note]", r.data.text, "bad"); showFailure(r.data.failure); }
        await refresh();
      });
    }
  });
  msg.focus();
}
