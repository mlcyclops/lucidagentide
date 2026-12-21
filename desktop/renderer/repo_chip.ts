// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/repo_chip.ts - P-REPO.1 (ADR-0406): the "which repo, and where do commits go" chip.
//
// One look everywhere a session is named: the titlebar (whatever the composer drives, Main or an attached
// spoke), the sidebar workspace bar, every lane card on the grid, every spoke on the orbit, the hub, and
// the spoke banner. The chip reads `repo · branch` then the push target (`GitHub owner/repo`). It exists
// ONLY for a repo that pushes to a hosted remote (repo_identity.hostedRepo): a plain folder, or git with no
// remote, gets no chip at all, never a warning. Clicking the titlebar chip opens the details with a link to
// the repo's web page. Wording comes from repo_identity.ts, so every surface says the same thing.

import { $ } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { popover, setTip } from "./ui.ts";
import type { LucidBridge, RepoContext, RepoView } from "./bridge.ts";
import { hostedRepo, pushLabel, pushSlug, repoTooltip } from "../repo_identity.ts";
import { providerLabel } from "../git_url.ts";
import { writeClipboard } from "./ctxmenu.ts"; // a copy that falls back when the browser refuses the Clipboard API

/** How much a chip says. `full`: repo, branch, push target. `compact`: repo and branch (tight spots that
 *  already name the push target elsewhere, or the hub). `push`: branch and push target only, for cards
 *  whose title usually IS the repo name (a spoke named after its folder). The tooltip always says it all. */
export type RepoChipVariant = "full" | "compact" | "push";

/** The chip's inner HTML for a hosted repo. */
export function repoChipHtml(v: RepoView, variant: RepoChipVariant = "full"): string {
  const at = v.branch || (v.head ? `@${v.head}` : "");
  const branch = at ? `<span class="rc-branch">${esc(at)}</span>` : "";
  const target = v.push?.host ? (v.push.provider === "other" ? `${v.push.host} ${pushSlug(v.push)}` : pushSlug(v.push)) : "";
  // One wrapper for arrow + slug, so the title bar hides the push target whole (#786), never an orphan arrow.
  const push = `<span class="rc-push">${icon("arrowRight", 11)}<span class="rc-slug">${esc(target)}</span></span>`;
  if (variant === "push") return `${icon("git", 12)}${branch}${push}`;
  return `${icon("git", 12)}<span class="rc-name">${esc(v.name)}</span>${branch}${variant === "compact" ? "" : push}`;
}

/** Paint a chip element in place (skips the DOM write when nothing changed, the grid polls often). Hidden,
 *  with nothing to hover, unless the session's repo pushes to a hosted remote. */
export function paintRepoChip(node: HTMLElement, ctx: RepoContext | undefined | null, variant: RepoChipVariant = "full"): void {
  const v = hostedRepo(ctx);
  if (!v || !ctx) {
    node.hidden = true;
    node.removeAttribute("data-tip");
    return;
  }
  const html = repoChipHtml(v, variant);
  if (node.dataset.rcSig !== html) {
    node.innerHTML = html;
    node.dataset.rcSig = html;
  }
  // The app's premium tooltip (ui.ts initTooltips), never the OS `title` box: a title line naming the repo,
  // then one fact per line (#tip .d is pre-line).
  const tip = repoTooltip(v, ctx);
  setTip(node, tip.title, tip.body);
  node.setAttribute("data-tip-icon", "git");
  node.hidden = false;
}

function detailHtml(v: RepoView, ctx: RepoContext, subject: string): string {
  const push = v.push;
  const provider = push?.host ? (providerLabel(push.provider) === "Git" ? push.host : providerLabel(push.provider)) : "";
  return `<div class="rc-pop">
    <div class="rc-pop-h">${icon("git", 14)}<b>${esc(v.name)}</b>${v.worktree ? `<span class="rc-tag">worktree</span>` : ""}<span class="rc-tag">${esc(subject)}</span></div>
    <div class="rc-pop-row"><span>Folder</span><code>${esc(v.root)}</code></div>
    <div class="rc-pop-row"><span>Branch</span><code>${esc(v.branch || (v.head ? `detached at ${v.head}` : "no commits yet"))}</code></div>
    <div class="rc-pop-row"><span>Pushes to</span><b>${esc(pushLabel(v))}</b></div>
    ${push?.host ? `<div class="rc-pop-row"><span>Remote</span><code>${esc(push.remote)} on ${esc(provider)}</code></div>` : ""}
    <p class="rc-pop-note">${ctx.source === "activity" ? "Known from the files this session changed or ran commands in." : "From the session's folder; it updates once the session changes a file."}${ctx.cwd && ctx.cwd !== v.root ? ` Session folder: ${esc(ctx.cwd)}.` : ""}</p>
    ${ctx.others.length ? `<div class="rc-pop-row"><span>Also changed</span><span>${ctx.others.map((o) => esc(o.name)).join(", ")}</span></div>` : ""}
    <div class="rc-pop-acts">
      ${push?.webUrl ? `<button class="btn-mini ok" data-rc-open="${esc(push.webUrl)}">${icon("link", 12)} Open ${esc(pushSlug(push))}</button>` : ""}
      <button class="btn-mini" data-rc-copy="${esc(v.root)}">${icon("copy", 12)} Copy folder path</button>
    </div>
  </div>`;
}

/** Open the details card for a chip. `subject` names whose repo this is ("Main", a spoke's name). Returns
 *  the card so a caller whose anchor can move (the spoke banner) can close it; null when nothing opened. */
export function openRepoDetails(anchor: HTMLElement, ctx: RepoContext, subject: string, openUrl: (url: string) => void, onClose?: () => void): { close: () => void } | null {
  const v = hostedRepo(ctx);
  if (!v) return null; // no chip is shown for it, so there is nothing to open
  const p = popover(anchor, detailHtml(v, ctx, subject), onClose);
  p.node.addEventListener("click", (e) => {
    const t = e.target instanceof HTMLElement ? e.target : null;
    const open = t?.closest<HTMLElement>("[data-rc-open]");
    if (open?.dataset.rcOpen) { openUrl(open.dataset.rcOpen); p.close(); return; }
    const copy = t?.closest<HTMLElement>("[data-rc-copy]");
    if (copy?.dataset.rcCopy) { void writeClipboard(copy.dataset.rcCopy).catch(() => { /* clipboard denied: the path is on screen */ }); p.close(); }
  });
  return p;
}

// ---------------------------------------------------------------------------------------- titlebar

export interface TitlebarRepoDeps {
  bridge: Pick<LucidBridge, "repoContext" | "fleetStatus">;
  /** The lane the composer drives, or null for Main. */
  getLaneTarget: () => { laneId: string; name: string } | null;
  openUrl: (url: string) => void;
  /** Main's repo, each time it is re-read (the sidebar workspace bar shows it too). */
  onMainContext: (ctx: RepoContext | null) => void;
}

const POLL_MS = 15_000;
let tbDeps: TitlebarRepoDeps | null = null;
let tbCtx: RepoContext | null = null;
let tbSeq = 0;

/** Wire the titlebar chip (#tbRepo) once. It follows the composer target and refreshes on its own. */
export function initTitlebarRepo(deps: TitlebarRepoDeps): void {
  tbDeps = deps;
  const btn = $("#tbRepo") as HTMLElement | null;
  btn?.addEventListener("click", () => {
    if (!tbCtx || !btn) return;
    const lane = deps.getLaneTarget();
    openRepoDetails(btn, tbCtx, lane ? `agent ${lane.name}` : "Main", deps.openUrl);
  });
  void refreshTitlebarRepo();
  window.setInterval(() => { if (document.visibilityState === "visible") void refreshTitlebarRepo(); }, POLL_MS);
}

/** Re-read the repo for whatever the composer drives now (after a switch, a turn, a workspace change). */
export async function refreshTitlebarRepo(): Promise<void> {
  if (!tbDeps) return;
  const seq = ++tbSeq;
  const lane = tbDeps.getLaneTarget();
  let ctx: RepoContext | null = null;
  if (lane) {
    const s = await tbDeps.bridge.fleetStatus().catch(() => null);
    ctx = s?.lanes.find((l) => l.id === lane.laneId)?.repo ?? null;
  } else {
    ctx = await tbDeps.bridge.repoContext().catch(() => null);
  }
  if (seq !== tbSeq) return; // a newer refresh (the target switched) owns the chip
  tbCtx = ctx;
  if (!lane) tbDeps.onMainContext(ctx);
  const btn = $("#tbRepo") as HTMLElement | null;
  if (!btn) return;
  paintRepoChip(btn, ctx);
  btn.classList.toggle("rc-on-lane", !!lane);
}
