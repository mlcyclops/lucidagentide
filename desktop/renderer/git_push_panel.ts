// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/git_push_panel.ts - P-GITPUSH.1 (ADR-0794): the Push section and Create PR inside the commit panel
// (git_ai_panel.ts, opened from Commit in an agent's Review changes dialog). No new layer: the force push confirm and
// the pull request form open inline in the same popover, and Esc still closes the panel as a whole.
//
//   Push         shown while there is something to push; the line above it says ahead/behind, "Pull first" when the
//                branch is behind (nothing pulls by itself), or why there is nothing to push (detached HEAD, no
//                remote). A refused push shows git's own output below the reason.
//   Force push   a secondary, red action shown only for a branch that diverged from its upstream and is not the
//                default branch; it asks first (focus moves to Cancel) and sends the commit it showed as the lease.
//   Create PR    with a signed-in gh, a pushed branch and no pull request: title, description, base branch (the
//                repository default first) and Draft (on). Draft with AI only fills the form; Create pull request is the
//                one click that submits. The link shows after, and the GitHub section switches to the new PR.
// The engine does the work (desktop/git_push.ts, POST /api/git-push/*); this module only draws and asks.

import { authHeaders } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { PrView } from "../git_ai.ts";
import type { PrCreated, PrDraft, PrForm, PushOutcome, PushView } from "../git_push.ts";

type Reply<T> = { ok: true; data: T } | { ok: false; error: string };
type Tone = "ok" | "bad" | "busy";

const NO_ANSWER = "The engine did not answer. Try again in a moment.";

async function call<T>(action: string, body: Record<string, unknown>): Promise<Reply<T>> {
  try {
    const res = await fetch(`/api/git-push/${action}`, { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) });
    const j = await res.json() as { ok?: unknown; data?: unknown; error?: unknown } | null;
    if (j?.ok === true && j.data != null) return { ok: true, data: j.data as T };
    return { ok: false, error: typeof j?.error === "string" && j.error ? j.error : NO_ANSWER };
  } catch { return { ok: false, error: NO_ANSWER }; }
}

/** PURE: whether the GitHub section offers Create PR, and the hint it shows when a push must come first. A missing or
 *  signed-out gh, an existing PR and a branch that cannot be pushed are already said elsewhere, so they add no hint. */
export function prOffer(pr: PrView | null, push: PushView | null): { offer: boolean; hint: string } {
  if (!pr || !push || pr.gh !== "ready" || pr.pr || push.state !== "ready") return { offer: false, hint: "" };
  if (!push.upstream || push.upstream.gone) return { offer: false, hint: "Push this branch first to open a pull request for it." };
  if (push.ahead > 0) return { offer: false, hint: "Push the new commits first, then open a pull request." };
  return { offer: true, hint: "" };
}

/** PURE: the note after a pull request draft, naming any cut. */
export function prDraftNote(d: Pick<PrDraft, "truncated" | "commits" | "total">): string {
  if (d.total > d.commits) return `Drafted from the newest ${d.commits} of this branch's ${d.total} commits. Read it before you create the pull request.`;
  if (d.truncated) return "Drafted from a shortened copy of this branch's commits and file summary (too long to send whole). Read it before you create the pull request.";
  return "Drafted from this branch's commits. Read and edit it before you create the pull request.";
}

/** The Push section, placed after the commit and hook sections. */
export const PUSH_SECTION = `<div class="cfg-sec" data-gitpush>
    <div class="cfg-lbl"><span>Push</span><span class="cur gitai-branch" data-gitpush-target></span></div>
    <p class="gitai-text" data-gitpush-state>Reading the branch\u2026</p>
    <p class="gitai-text gitai-hint gitpush-where" data-gitpush-where hidden></p>
    <div class="gitai-acts" data-gitpush-acts hidden>
      <button class="btn-mini danger" type="button" data-gitpush-force hidden data-tip="Force push|Replace the remote branch with this one. Asks first, and is refused if the remote moved since it was read. Never offered for the default branch.">Force push\u2026</button>
      <button class="btn-mini ok" type="button" data-gitpush-push data-tip="Push|Send this branch's commits to the address shown. This repository's own pre-push hook runs first.">${icon("send", 11)} Push</button>
    </div>
    <div class="gitpush-confirm" data-gitpush-confirm role="group" aria-label="Confirm force push" hidden>
      <p class="gitai-text" data-gitpush-confirm-text></p>
      <div class="gitai-acts">
        <button class="btn-mini" type="button" data-gitpush-cancel>Cancel</button>
        <button class="btn-mini danger" type="button" data-gitpush-force-go>Force push</button>
      </div>
    </div>
    <p class="gitai-text" data-gitpush-note role="status" hidden></p>
    <pre class="gitai-out" data-gitpush-out hidden></pre>
  </div>`;

/** Create PR's button, hint and form, placed inside the GitHub section. */
export const PR_BLOCK = `<div class="gitai-acts" data-gitpr-acts hidden>
      <button class="btn-mini ok" type="button" data-gitpr-open aria-expanded="false" data-tip="Create PR|Open a pull request for this branch on GitHub. You read the title and description before anything is sent.">${icon("git", 11)} Create PR</button>
    </div>
    <p class="gitai-text gitai-hint" data-gitpr-hint hidden></p>
    <div class="gitpr-form" data-gitpr-form role="group" aria-label="New pull request" hidden>
      <label class="gitpr-field"><span class="gitpr-lbl">Title</span><input class="prov-key" type="text" data-gitpr-title maxlength="256" spellcheck="true" placeholder="Pull request title" /></label>
      <label class="gitpr-field"><span class="gitpr-lbl">Description</span><textarea class="gitai-msg" data-gitpr-body rows="6" maxlength="20000" spellcheck="true" placeholder="What changed and why"></textarea></label>
      <label class="gitpr-field"><span class="gitpr-lbl">Merge into</span><select class="prov-key" data-gitpr-base></select></label>
      <label class="gitpr-check"><input type="checkbox" data-gitpr-draft checked /><span>Open as a draft (not ready for review yet)</span></label>
      <p class="gitai-text gitai-hint gitpush-where" data-gitpr-where hidden></p>
      <div class="gitai-acts">
        <button class="btn-mini" type="button" data-gitpr-ai data-tip="Draft with AI|Write a title and description from this branch's commits. It only fills the form; nothing is sent to GitHub.">${icon("sparkle", 11)} Draft with AI</button>
        <button class="btn-mini" type="button" data-gitpr-cancel>Cancel</button>
        <button class="btn-mini ok" type="button" data-gitpr-submit>Create pull request</button>
      </div>
    </div>
    <p class="gitai-text" data-gitpr-note role="status" hidden></p>`;

export interface GitPushHost {
  laneId: string;
  reposition(): void;
  /** Re-read and repaint the GitHub section (it calls setPr back). */
  refreshPr(): Promise<void>;
}

/** Wire the Push section and Create PR inside an open commit panel. */
export function mountGitPush(root: HTMLElement, host: GitPushHost): { refresh(): Promise<void>; setPr(v: PrView | null): void } {
  const q = <T extends HTMLElement>(sel: string): T => root.querySelector(sel) as T;
  const title = q<HTMLInputElement>("[data-gitpr-title]");
  const body = q<HTMLTextAreaElement>("[data-gitpr-body]");
  const base = q<HTMLSelectElement>("[data-gitpr-base]");
  const draftBox = q<HTMLInputElement>("[data-gitpr-draft]");
  const form = q<HTMLElement>("[data-gitpr-form]");
  const confirm = q<HTMLElement>("[data-gitpush-confirm]");
  let push: PushView | null = null;
  let pr: PrView | null = null;
  /** The remote address the open pull request form was read with; Create sends it back. */
  let formKey = "";
  const say = (sel: string, text: string, tone?: Tone): void => {
    const n = q<HTMLElement>(sel);
    n.textContent = text;
    if (tone) n.dataset.tone = tone;
    else delete n.dataset.tone;
    n.hidden = !text;
  };
  const setBusy = (on: boolean): void => {
    for (const b of root.querySelectorAll<HTMLButtonElement>("[data-gitpush] button, [data-gitpr-acts] button, [data-gitpr-form] button")) b.disabled = on;
  };
  const showActs = (): void => {
    q<HTMLElement>("[data-gitpush-acts]").hidden = !confirm.hidden || !(push?.canPush || push?.canForce);
  };
  const closeForm = (refocus: boolean): void => {
    if (form.hidden) return;
    form.hidden = true;
    q<HTMLElement>("[data-gitpr-open]").setAttribute("aria-expanded", "false");
    paintOffer();
    if (refocus) q<HTMLElement>("[data-gitpr-open]").focus();
  };
  const paintOffer = (): void => {
    const o = prOffer(pr, push);
    if (!o.offer) closeForm(false);
    q<HTMLElement>("[data-gitpr-acts]").hidden = !o.offer || !form.hidden;
    say("[data-gitpr-hint]", o.hint);
    host.reposition();
  };
  const hideConfirm = (refocus: boolean): void => {
    if (confirm.hidden) return;
    confirm.hidden = true;
    showActs();
    if (refocus) q<HTMLElement>("[data-gitpush-force]").focus();
    host.reposition();
  };
  const paintPush = (v: PushView): void => {
    push = v;
    const up = v.upstream && !v.upstream.gone ? `${v.upstream.remote}/${v.upstream.branch}` : v.remote;
    q<HTMLElement>("[data-gitpush-target]").textContent = up;
    say("[data-gitpush-state]", v.text, v.urlWas ? "bad" : undefined);
    say("[data-gitpush-where]", v.url ? `Pushes to ${v.url}.${v.prePush ? " Runs this repository's pre-push hook first." : ""}` : "");
    q<HTMLElement>("[data-gitpush-push]").hidden = !v.canPush;
    q<HTMLElement>("[data-gitpush-force]").hidden = !v.canForce;
    if (!v.canForce) hideConfirm(false);
    showActs();
    paintOffer();
  };
  const refresh = async (): Promise<void> => {
    const r = await call<PushView>("state", { laneId: host.laneId });
    if (!root.isConnected) return;
    if (r.ok) { paintPush(r.data); return; }
    say("[data-gitpush-state]", r.error, "bad");
    q<HTMLElement>("[data-gitpush-acts]").hidden = true;
    host.reposition();
  };

  const runPush = async (action: "push" | "force"): Promise<void> => {
    const lease = push?.upstream?.sha ?? "";
    const urlKey = push?.urlKey ?? "";
    hideConfirm(false);
    setBusy(true);
    say("[data-gitpush-note]", action === "force" ? "Force pushing with a lease\u2026" : "Pushing. Your pre-push hook runs first\u2026", "busy");
    q<HTMLElement>("[data-gitpush-out]").hidden = true;
    const r = await call<PushOutcome>(action, { laneId: host.laneId, urlKey, ...(action === "force" ? { lease } : {}) });
    if (!root.isConnected) return;
    setBusy(false);
    if (!r.ok) { say("[data-gitpush-note]", r.error, "bad"); await refresh(); return; }
    say("[data-gitpush-note]", r.data.text, r.data.pushed ? "ok" : "bad");
    const out = q<HTMLElement>("[data-gitpush-out]");
    out.textContent = r.data.detail;
    out.hidden = !r.data.detail;
    paintPush(r.data.view);
  };
  const openConfirm = (): void => {
    const up = push?.upstream;
    if (!push || !up) return;
    q<HTMLElement>("[data-gitpush-confirm-text]").textContent = `Replace ${up.remote}/${up.branch} (now at ${up.sha.slice(0, 7)}) with your ${push.branch}? Commits that are only on the remote leave that branch. If the remote moved since this was read, git refuses and nothing is replaced.`;
    confirm.hidden = false;
    showActs();
    host.reposition();
    q<HTMLElement>("[data-gitpush-cancel]").focus();
  };
  const openForm = async (): Promise<void> => {
    setBusy(true);
    say("[data-gitpr-note]", "Reading the branches\u2026", "busy");
    const r = await call<PrForm>("pr-form", { laneId: host.laneId });
    if (!root.isConnected) return;
    setBusy(false);
    if (!r.ok) { say("[data-gitpr-note]", r.error, "bad"); host.reposition(); return; }
    say("[data-gitpr-note]", "");
    base.innerHTML = r.data.bases.map((b) => `<option value="${esc(b)}"${b === r.data.base ? " selected" : ""}>${esc(b)}</option>`).join("");
    formKey = r.data.urlKey;
    say("[data-gitpr-where]", r.data.url ? `The branch is on ${r.data.url}` : "");
    form.hidden = false;
    q<HTMLElement>("[data-gitpr-open]").setAttribute("aria-expanded", "true");
    paintOffer();
    title.focus();
  };
  const draftPr = async (): Promise<void> => {
    setBusy(true);
    say("[data-gitpr-note]", "Drafting from this branch's commits\u2026", "busy");
    const r = await call<PrDraft>("pr-draft", { laneId: host.laneId, base: base.value });
    if (!root.isConnected) return;
    setBusy(false);
    if (!r.ok) { say("[data-gitpr-note]", r.error, "bad"); host.reposition(); return; }
    title.value = r.data.title;
    body.value = r.data.body;
    say("[data-gitpr-note]", prDraftNote(r.data), "ok");
    host.reposition();
    title.focus();
  };
  const createPr = async (): Promise<void> => {
    const draft = draftBox.checked;
    setBusy(true);
    say("[data-gitpr-note]", "Creating the pull request on GitHub\u2026", "busy");
    const r = await call<PrCreated>("pr-create", { laneId: host.laneId, title: title.value, body: body.value, base: base.value, draft, urlKey: formKey });
    if (!root.isConnected) return;
    setBusy(false);
    if (!r.ok) { say("[data-gitpr-note]", r.error, "bad"); host.reposition(); return; }
    closeForm(false);
    title.value = "";
    body.value = "";
    const note = q<HTMLElement>("[data-gitpr-note]");
    const what = `${draft ? "Draft pull request" : "Pull request"}${r.data.pr ? ` #${r.data.pr.number}` : ""} created`;
    const url = /^https:\/\//.test(r.data.url) ? r.data.url : "";
    note.innerHTML = url ? `${esc(what)}: <a href="${esc(url)}" target="_blank" rel="noopener noreferrer" data-gitpr-link>${esc(url)}</a>` : `${esc(what)}.`;
    note.dataset.tone = "ok";
    note.hidden = false;
    await host.refreshPr();
    root.querySelector<HTMLElement>("[data-gitpr-link]")?.focus();
  };

  root.addEventListener("click", (ev) => {
    const t = ev.target as HTMLElement;
    if (t.closest("[data-gitpush-push]")) void runPush("push");
    else if (t.closest("[data-gitpush-force-go]")) void runPush("force");
    else if (t.closest("[data-gitpush-force]")) openConfirm();
    else if (t.closest("[data-gitpush-cancel]")) hideConfirm(true);
    else if (t.closest("[data-gitpr-open]")) void openForm();
    else if (t.closest("[data-gitpr-cancel]")) closeForm(true);
    else if (t.closest("[data-gitpr-ai]")) void draftPr();
    else if (t.closest("[data-gitpr-submit]")) void createPr();
  });

  void refresh();
  return { refresh, setPr: (v) => { pr = v; paintOffer(); } };
}
