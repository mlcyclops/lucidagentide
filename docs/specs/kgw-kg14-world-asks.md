# P-WORLDS.KG14: agent asks in the Knowledge World (binding contract)

ADR-0719. The owner asked that a tool-call approval (or any ask an agent blocks on) float in the Knowledge World's
upper-left corner, naming the agent that needs it, with enough to decide, answered there without leaving the world.

## 1. Sources (nothing new in the engine)

- **Main chat:** the `permission` ChatEvent (`desktop/acp_backend.ts`): `{type:"permission"; id; tool; detail;
  options:{optionId,name,kind?}[]; url?; egress?; localFile?; exec?; program?; reason?; danger?}`. Answered by
  `respondMain(id, optionId | null)` (app.ts: the chat card's own pick, else `bridge.respondPermission`), which also
  emits `{type:"permission-resolved", id}` on `vizBus` from source `main`.
- **Lanes:** the lane `permission` LaneEvent `{summary, kind}` on `vizBus` (source = lane id) and the fleet poll's
  `LaneView.pendingApproval {id, summary, kind}` with `status: "needs-approval"`. Answered by
  `fleetAnswer(laneId, askId, allow, scope "once" | "session")`.
- **Merging:** reuse `viz_model.ts` as a headless model: `createVizState`, `applyEvent`, `applyFleet`,
  `pendingApprovals`, `resolveApproval`, `drainNewApprovals`, `askChoice`, `HUB_ID`, `MAIN_ASK_MS`. Never
  re-implement the ask rules (one open ask per lane, subagent asks folded onto their owner, the poll grace).
- **Asks raised before the world opened:** `mainPending()` returns the main chat's still-open permission events (app
  keeps them); they are replayed into the model on start. Lanes come from the first poll.

## 2. Module `desktop/renderer/kgw_asks.ts` (new, BUSL header)

```ts
export interface KgwMainPermission { type: "permission"; id: string; tool: string; detail: string;
  options: { optionId: string; name: string; kind?: string }[]; url?: string; egress?: boolean; localFile?: boolean;
  exec?: boolean; program?: string; reason?: string; danger?: boolean }

export interface KgwAsksDeps {
  stage: HTMLElement;                       // the world's stage (position: relative); the stack mounts in it
  fleetStatus(): Promise<{ lanes: LaneView[]; masterModel?: string } | null>;
  fleetAnswer(laneId: string, askId: string, allow: boolean, scope?: "once" | "session"): Promise<{ ok: boolean } | null>;
  respondMain(id: string, optionId: string | null): void;
  explainCommand(command: string): Promise<{ ok: boolean; text?: string; error?: string } | null>;
  mainPending(): readonly KgwMainPermission[];
  /** A new ask arrived while the world is open (the view pings and shows a one-line notice). */
  onArrive?(count: number, newest: KgwAskView): void;
  now?(): number;
}

export interface KgwAskView {
  id: string; agent: string; model: string; lane: boolean;
  type: "tool" | "exec" | "egress" | "file"; tool: string; summary: string; danger: boolean;
  reason: string | null; url: string | null; program: string | null;
  canAlways: boolean;      // main: askChoice(options,"always") exists; lane: always true ("Allow for this session")
  expiresAt: number;
}

export interface KgwAsksProbe {
  started: boolean; collapsed: boolean; count: number;
  shown: string[];                         // ids of the cards on screen, top to bottom
  asks: (KgwAskView & { expiresIn: number; busy: boolean; error: string | null; explained: string | null })[];
}

export interface KgwAsks {
  start(): void;   // subscribe vizBus, replay mainPending, poll fleetStatus now and every POLL_MS (3000)
  stop(): void;    // unsubscribe, stop polling, remove the stack (state dropped)
  probe(): KgwAsksProbe;
  /** Answer from outside (the demo or a keyboard path): "once" | "always" | "deny". False when not open. */
  answer(id: string, choice: "once" | "always" | "deny"): Promise<boolean>;
}
export function createKgwAsks(d: KgwAsksDeps): KgwAsks;
```

- A 1 s timer repaints countdowns and drops asks past `expiresAt` (the engine already denied them, fail-closed);
  it also calls `drainNewApprovals` and fires `onArrive` for each new batch. The poll applies `applyFleet` with
  every lane (`id, name, model, status, pendingApproval`), so lane nodes exist before their bus events.
- Agent name: Main's node is "Main agent"; a lane's node name; the model (node.model) shown muted after it.
- Answers: main `once`/`always` → `respondMain(id, askChoice(options, choice)?.optionId)`; main `deny` →
  `respondMain(id, askChoice(options,"deny")?.optionId ?? null)`. Lane: `fleetAnswer(lane, askId, choice !== "deny",
  choice === "always" ? "session" : "once")`. While answering the card's buttons are disabled; on success the ask
  is resolved in the model and the card leaves; on `null` or `ok:false` the card stays with a one-line error ("Not
  answered here. Answer it in the Fleet panel.").

## 3. The stack (UI)

- `.kgw-asks` absolutely positioned at the stage's top-left (left 14px, top 14px), width min(380px, 100% - 28px),
  z-index above the world's HUDs and dialogs (the asks block agents), below app-level toasts. It sets
  `--kgw-asks-h` on the stage to its height (ResizeObserver) so the groom HUD below can move down
  (`top: calc(14px + var(--kgw-asks-h, 0px))`).
- Header pill (one line): an amber dot, "N agent(s) need you", a collapse/expand button. Collapsed: only the pill.
- Up to 3 cards expanded, oldest first (they expire first); more: "+N more" button expands the rest (scrolls within
  a max-height of 70% of the stage).
- A card (`[data-kgw-ask="<id>"]`, `data-danger` when danger):
  - row 1 (one line): agent name, model (muted, ellipsis), a type chip (Command, Website, File, Tool);
  - row 2 (one line): tool name, and "Auto-deny in m:ss" on the right;
  - the preview (block, never in a flex row with labels): for a command a monospace box (`white-space:pre-wrap`,
    clamped to 4 lines with a "Show all" toggle); for a website the URL's host in bold then the full URL; else the
    summary; then "Why: <reason>" when given, and the program when given;
  - danger: a red left border and a one-line "Review closely: runs on your machine" (command), "Opens a site"
    (website) or "Changes files" (file);
  - Explain (commands only): calls `explainCommand(summary)`, shows the answer in a block labeled "AI explanation,
    check it" (escaped text; on failure "No explanation available");
  - buttons (one line, `btn-mini`): Allow once (primary), Always allow (main when offered) or Allow for this session
    (lane), Deny (danger). `data-kgw-ask-act="once|always|deny|explain|more|collapse"`.
- Every agent-supplied string goes through `esc` or `textContent`; nothing untrusted is set as HTML. No em dash
  (U+2014) or en dash in any string. Labels one line with ellipsis (invariant 11); prose sits in block children.
- Arrival never takes focus (the user may be walking or playing the harmonica); the cards are keyboard reachable
  (Tab) and buttons answer on Enter or Space. No new global shortcut.
- Reduced motion: no slide-in animation.

## 4. View integration (`kgw_view.ts`, app.ts)

- `KgwDeps.asks?: Omit<KgwAsksDeps, "stage" | "onArrive" | "now">`; the view creates the stack on open (after the
  stage exists), starts it, stops it on close. `onArrive` plays `playAsk()` (kgw_sound: a soft two-note ping) and
  `showNotice("<agent> needs your approval", 4000)`.
- Probe: `asks: () => asks?.probe() ?? null`.
- app.ts keeps `openMainPerms: Map<id, permission event>` (set when the chat card is made, deleted when answered)
  and passes `mainPending: () => [...openMainPerms.values()]`, `respondMain` (the existing one), `fleetStatus`,
  `fleetAnswer`, `explainCommand` from the bridge.

## 5. Proof

`desktop/scripts/demo_p_worlds_kg14.mjs`: QA engine + seeded lanes (`seed_fleet.mjs --lanes 2`): inside the world,
the asks arrive as cards naming their lanes; one is allowed once, one denied, the main chat's ask is allowed; the
cards leave and the lanes continue (fleet status leaves needs-approval); wide and narrow; auditBoxes clean on
`.kgw-asks`; no page error.
