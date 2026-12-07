// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/git_ai_panel.ts - P-GITAI.1 (ADR-0783): the commit panel the Commit button in an agent's Review
// changes dialog opens (the card's Changes button opens that dialog). Opened from the dialog, popover() lifts the
// panel one layer above it (popoverLayer, ADR-0632); Esc closes the panel first and hands focus back to Commit.
// Commit the agent's staged changes with a message the user writes or drafts with AI (the draft only fills the box),
// and when a hook rejects the commit, Fix with AI stages one constrained repair prompt on that agent. For an agent
// whose branch has a GitHub pull request, failing checks and review comments can be sent to it the same way; a
// missing or signed-out GitHub CLI is said in place of those buttons. The engine does the work (desktop/git_ai.ts,
// POST /api/git-ai/*); this module only draws and asks. Push and Create PR (P-GITPUSH.1, ADR-0794) are drawn and
// wired by git_push_panel.ts inside the same panel.

import { authHeaders } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { popover } from "./ui.ts";
import { PR_BLOCK, PUSH_SECTION, mountGitPush } from "./git_push_panel.ts"; // P-GITPUSH.1 (ADR-0794)
import type { CommitFailureKind, FailureView, PrView, SentView, StatusView } from "../git_ai.ts";

type Reply<T> = { ok: true; data: T } | { ok: false; error: string };
type CommitData = { head: string } | { refused: CommitFailureKind; text: string; failure: FailureView | null };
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

/** PURE: the GitHub section: its words, and whether the two send buttons show (only with a signed-in CLI and a PR). */
export function prSection(v: PrView | null): { text: string; sends: boolean } {
  if (!v) return { text: "Checking GitHub\u2026", sends: false };
  if (v.gh !== "ready" || !v.pr) return { text: v.note, sends: false };
  return { text: `Pull request #${v.pr.number}: ${v.pr.title}`, sends: true };
}

/** PURE: what the user reads after a prompt went to the agent. */
export function sentText(agent: string, d: SentView): string {
  if (d.duplicate) return `This was already sent to ${agent}.`;
  return `Sent to ${agent}. It runs when the agent is free (${d.queued} waiting).`;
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
    <textarea class="gitai-msg" data-gitai-msg rows="4" maxlength="4000" spellcheck="true" placeholder="Commit message" aria-label="Commit message"></textarea>
    <div class="gitai-acts">
      <button class="btn-mini" type="button" data-gitai-draft data-tip="Draft with AI|Write a message from the staged diff. It only fills the box; nothing is committed.">${icon("sparkle", 11)} Draft with AI</button>
      <button class="btn-mini ok" type="button" data-gitai-commit data-tip="Commit|Commit the staged files with this message. Your git hooks run first.">${icon("check", 11)} Commit</button>
    </div>
    <p class="gitai-text" data-gitai-note role="status" hidden></p>
  </div>
  <div class="cfg-sec" data-gitai-fail hidden>
    <div class="cfg-lbl"><span data-gitai-fail-title>Hook output</span></div>
    <pre class="gitai-out" data-gitai-out></pre>
    <div class="gitai-acts">
      <button class="btn-mini" type="button" data-gitai-fix data-tip="Fix with AI|Send this agent one prompt to fix what the hook reports. It keeps every hook on and never commits or pushes.">${icon("sparkle", 11)} Fix with AI</button>
    </div>
    <p class="gitai-text gitai-hint">The agent fixes only what the hook reports, keeps every hook on, and never commits or pushes. You commit after.</p>
  </div>
  ${PUSH_SECTION}
  <div class="cfg-sec">
    <div class="cfg-lbl"><span>GitHub</span></div>
    <p class="gitai-text" data-gitai-pr>Checking GitHub\u2026</p>
    <div class="gitai-acts" data-gitai-pr-acts hidden>
      <button class="btn-mini" type="button" data-gitai-checks data-tip="Send failing checks|Send this agent the failing checks with the end of their logs, to fix only those.">Send failing checks</button>
      <button class="btn-mini" type="button" data-gitai-reviews data-tip="Send review comments|Send this agent the pull request's review comments, to address only those.">Send review comments</button>
    </div>
    ${PR_BLOCK}
    <p class="gitai-text" data-gitai-pr-note role="status" hidden></p>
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
  // With nothing staged, Draft and Commit cannot succeed: they stay disabled and the staged line says why.
  let nothingStaged = false;
  const syncActs = (): void => { for (const sel of ["[data-gitai-draft]", "[data-gitai-commit]"]) q<HTMLButtonElement>(sel).disabled = nothingStaged; };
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
    syncActs();
    const list = q<HTMLElement>("[data-gitai-files]");
    list.innerHTML = s.files.map((f) => `<li data-tip="${esc(tipValue(f))}">${esc(f)}</li>`).join("") + (s.filesMore ? `<li>and ${s.filesMore} more</li>` : "");
    list.hidden = !s.files.length;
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
  const paintPr = (r: Reply<PrView>): void => {
    const v = prSection(r.ok ? r.data : { gh: "ready", pr: null, note: r.error });
    q<HTMLElement>("[data-gitai-pr]").textContent = v.text;
    q<HTMLElement>("[data-gitai-pr-acts]").hidden = !v.sends;
    gitPush.setPr(r.ok ? r.data : null);
    pop.reposition();
  };
  const readPr = async (): Promise<void> => {
    const r = await call<PrView>("pr", { laneId: lane.id });
    if (root.isConnected) paintPr(r);
  };
  // P-GITPUSH.1 (ADR-0794): Push and Create PR live in the same panel.
  const gitPush = mountGitPush(root, { laneId: lane.id, reposition: () => pop.reposition(), refreshPr: readPr });

  void refresh();
  void readPr();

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
        if ("head" in r.data) {
          msg.value = "";
          say("[data-gitai-note]", `Committed ${r.data.head}.`, "ok");
          void gitPush.refresh(); // Push appears with the new commit
        } else {
          say("[data-gitai-note]", r.data.text, "bad");
          showFailure(r.data.failure);
        }
        await refresh();
      });
      return;
    }
    if (t.closest("[data-gitai-fix]")) {
      busy(true);
      void call<SentView>("fix", { laneId: lane.id }).then((r) => {
        busy(false);
        say("[data-gitai-note]", r.ok ? sentText(lane.name, r.data) : r.error, r.ok ? "ok" : "bad");
        if (r.ok) showFailure(null);
        pop.reposition();
      });
      return;
    }
    const send = t.closest("[data-gitai-checks], [data-gitai-reviews]");
    if (send) {
      const checks = send.hasAttribute("data-gitai-checks");
      busy(true);
      say("[data-gitai-pr-note]", checks ? "Reading the failing checks\u2026" : "Reading the review comments\u2026", "busy");
      void call<SentView>(checks ? "send-checks" : "send-reviews", { laneId: lane.id }).then((r) => {
        busy(false);
        say("[data-gitai-pr-note]", r.ok ? sentText(lane.name, r.data) : r.error, r.ok ? "ok" : "bad");
        pop.reposition();
      });
    }
  });
  msg.focus();
}
