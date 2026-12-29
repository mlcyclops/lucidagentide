# UX PR checklist

The standing check for every pull request that touches a UI or UX surface of LUCID Agent IDE
(AGENTS.md invariant #12, ADR-0617). The baseline it protects is `docs/UX-REVIEW.md`.

## When it applies

Any changed path under `desktop/renderer/**` (except `*.test.ts`, `*.bundle.js`, `vendor/`),
`desktop/*.html`, `mockups/**`, or the Rust app's UI:
`native/crates/{lucid-app,lucid-ui,lucid-ui-kit,lucid-webview}/src/**` and
`native/crates/lucid-ui-kit/fonts/**` (except `*.md`, `tests.rs`, `*_tests.rs` and anything under a
`tests/` directory). `lucid-webview` counts because it places and shows web pages over the window.
CI (`tools/ux_pr_gate.ts`, job "UX review gate (PR)" in
`.github/workflows/ux-gate.yml`) then requires the "UX review" section of
`.github/pull_request_template.md` in the PR body with every box ticked, or one line:

```
UX: N/A (the concrete reason)
```

N/A is for changes with no user-visible effect (comments, a refactor with identical output, a test
helper). A placeholder reason (`reason`, `why`, empty) does not count.

On a Rust UI change the reason has to be about what the user sees. One that only names the place of the
change ("Rust port only", "no desktop/renderer change") does not count, because 36 of 47 merged Rust UI
PRs had said N/A and the checklist never ran on the Rust app. The gate reads a reason as place-only when
it mentions Rust, native, egui, Electron, the renderer, mockups or `desktop/` and does not also say "no
visible", "nothing visible", "identical" or "comment". Tick the checklist, or write for example
`UX: N/A (no visible change: refactor, same output)`.

Independently of the checklist, the gate scans every ADDED line of a UI file for an em dash (U+2014)
and fails with `file:line`.

Run it locally before pushing:

```
gh pr view --json body --jq .body > pr_body.md
bun run tools/ux_pr_gate.ts --base origin/master --head HEAD --body-file pr_body.md
```

A stack of PRs, each with its own body and its own changes, from the top PR down to the lowest open one
(needs `GH_TOKEN`, for example from `gh auth token`, and the branches fetched):

```
GH_TOKEN=$(gh auth token) bun run tools/ux_pr_gate.ts --stack <number of the top PR>
```

After editing the PR body, re-run the CI job: it fetches the current body from the API.

## The checklist

Tick a box only when it is true. Each item names what a reviewer should be able to verify.

1. **Complexity budget.** A PR that adds a control, settings card, rail button, title-bar chip,
   inspector tab or overlay type must remove, merge, or justify one, and state the new count in the
   "Complexity count" line (for example `left rail: 15 -> 15 (merged Jobs into Fleet)`). Baseline counts
   live in `docs/UX-REVIEW.md` section 2; update them in the same PR. "Justify" means a sentence naming
   the user task that cannot be done without it. New settings go into an existing category, never a
   new top-level card, unless the category list itself is reviewed.
2. **Discoverability.** Every button, chip or link that opens a surface lands on the relevant
   section, expanded and scrolled into view, in FRONT of whatever is open (Fleet dock, Creator Studio,
   Ask Lucid). A button labelled "Workspace" that opens Settings at the top, or behind the Fleet dock,
   is a bug. Name the deep-link target in the PR (`openSettings("workspace")` or equivalent).
3. **Z-order.** A new overlay (flyout, modal, popover, drawer, toast, full-screen dock) declares its
   layer against the stack in `docs/UX-REVIEW.md` "Overlay stack" and uses a token from that stack,
   not a fresh magic number. State which surfaces it covers and which cover it. The Rust app keeps the
   same order with egui layers, and hides a web page (`lucid-webview`) under an overlay, because a web
   view draws over the window.
4. **Text layout (invariant #11).** Row labels stay on one line and ellipsize, grid tracks are
   `minmax(220px, 1fr)` or wider, chips are `white-space: nowrap`, and no flex row holds raw text plus
   inline tags as siblings. Mockups reuse the real component CSS. The Rust app has no CSS: a one-line
   label is cut with an ellipsis (`one_line_label` in `lucid-ui-kit`) and grids keep the 220px minimum.
5. **No em dashes.** No U+2014 in any added string, comment, doc or commit message. Use a comma,
   colon, period or hyphen. (Enforced by the gate on UI files.)
6. **Honest states.** Empty, loading and error states say what is true: "No sessions yet" beats a
   grid of zeros; "Not connected" beats a silent blank; a failed action says what failed and what to do.
   Never show fake success, a spinner with no timeout, or metrics that read 0 because nothing loaded.
7. **Keyboard and focus.** Esc closes the topmost overlay only. Opening an overlay moves focus into
   it; closing returns focus to the opener. Every icon-only button has an accessible name
   (`aria-label`; in the Rust app, its accesskit name) and a tooltip that says what it opens, not just a
   noun. Tab order follows reading order.
8. **Light and dark themes.** Checked in both. No hard-coded colors outside the theme variables (in the
   Rust app, the kit's `Palette`); contrast holds for text, focus rings and disabled states.
9. **New-user path.** A first-run user (no provider, no workspace, Community edition) can reach the
   change and understand it without docs. Jargon (ACP, KG, SWR, lanes, spokes) is either avoided or
   explained in the surface itself. Advanced controls hide behind a disclosure, not on the first screen.
10. **Served bytes.** Renderer edits are invisible until the bundle is rebuilt (AGENTS.md END step 4):
    run `cd desktop && bun run build-renderer`, boot the engine, fetch `/app.js` and `/styles.css`, grep a
    marker the change introduced (and one retired marker that must be absent). Attach a screenshot or
    short recording of the running app, both themes when color changed.
    **Rust app:** there is no bundle to grep. See the changed screen in the built app
    (`cargo run -p lucid-app` from `native/`) and attach a before and an after screenshot.
11. **Real-UI check.** Unit tests cannot see layering. Drive the changed control with real input
    (puppeteer-core over CDP against an isolated QA engine or a second instance) in every layout it
    lives in: Ask Lucid docked right, docked bottom and floating; the Fleet window docked and free; a
    narrow and a wide window. Assert what the user sees: `document.elementFromPoint` at each control's
    center hits that control, menus stay inside the window, Esc closes only the topmost overlay. Keep the
    check as a re-runnable `desktop/scripts/demo_<id>.mjs` (pattern: `demo_p_askplus_1.mjs`) and run it
    once against the old behavior to prove it fails. ADR-0632: the Ask Lucid "+" menu opened behind its
    own panel while every unit test passed.
    **Rust app:** an `egui_kittest` test that presses and types with real input events (pointer and keys
    at positions, not state calls) in every layout the control lives in (docked and floating; 940x600
    smallest, 1320x860 default, 1920x1080, 2560x1440). It proves the topmost thing at the control's
    center is the control, presses Esc, and failed once against the old behavior. It stays in
    `native/crates/<crate>/tests/`.
12. **Spacing.** One standard, measured in the running app by `auditBoxes` in
    `desktop/scripts/demo_p_spacing_1.mjs`: boxed controls (fields, selects, filled buttons, bordered
    cards and notes) that are not nested sit at least 6px apart and never overlap; text fields stacked on
    one left edge share one width (join the rows in a `.prov-grid`); sibling cards are one even gap apart
    and collapsed card headers share one height. Settings uses the tokens `--set-gap-card` (12px),
    `--set-pad` (14px) and `--set-gap-row` (10px); a new card or form inherits them, it does not set its
    own margins. Settings is covered by `verifySettingsSpacing` (both layouts, every category, every card
    open, every disclosure open); another surface calls `auditBoxes(rootSelector, 6)` from its own
    `demo_<id>.mjs`. A segmented control or split button whose parts touch on purpose carries `data-joined`.
    **Rust app:** `audit_harness` in `native/crates/lucid-ui-kit/src/audit.rs` (feature `kittest`, the
    same three rules as `auditBoxes`) is clean on the changed surface at the sizes of item 11, light and
    dark. From `native/crates/lucid-ui/tests/shell.rs`:

    ```rust
    use lucid_ui_kit::audit::audit_harness;
    let mut h = Harness::builder().with_size(size).build_ui_state(|ui, shell: &mut Shell| shell.ui(ui), shell);
    h.run();
    let report = audit_harness(&h);
    assert!(report.is_clean(), "{name}: {report:?}");
    ```

## Prompt bars

AGENTS.md invariant #13, ADR-0753. LUCID's prompt bars (the main composer, each Fleet lane card, the
Agent Worlds panel's Direct and Talk boxes, Ask Lucid) are listed in `tools/prompt_bars.json`, each
with its goal and what it carries. A bug found on one bar is checked on the others, and a feature added
to one is offered on every bar whose goal includes it.

The gate applies whether or not the UI checklist does: a PR that changes a file every bar shares
(`shared` in the registry, for example `attach_ui.ts`, `desktop/attachments.ts` or the PDF reader), or
adds a line in a bar's module that uses the shared attach or send helpers (`markers`) or that bar's own
controls (`ui`), carries one line that names every bar id:

```
Prompt bars: composer, fleet-lane, worlds-panel, ask-lucid fixed; worlds-talk N/A (text only by goal)
```

or `Prompt bars: all` when the change covers each one. A change to attaching or dictation also runs
`make demo-P-PROMPTBARS.1`, which drives the "+" of every bar that carries files with a PDF and an
image, and the Dictate button of every bar that carries dictation (a stub speech-to-text engine and the
browser's fake microphone). A new prompt bar goes into the registry in the PR that adds it;
`tools/ux_pr_gate.test.ts` fails when a renderer module builds a file tray, a "+" menu or a Dictate
button and is not listed.

In the Rust app, a bar's `rust` entry in the registry lists the files and directories (ending in `/`)
that hold that bar, and `shared` lists the Rust files every bar shares; a changed non-test `.rs`
file there needs the line too. Agent Worlds is not in the Rust app, so its two bars have no `rust`
entry. The Fleet lane card's prompt field shares `areas/fleet/actions/draw.rs` with the card's other
controls, so a change to those needs the line as well. The staged strip is drawn in
`areas/fleet/lane/view.rs`, which holds the whole card and is not listed: write the line yourself when
you change the strip there. `make demo-P-PROMPTBARS.1` drives the Electron app only; check a Rust bar
with its `egui_kittest` tests.

## Reviewer notes

- A checked box is a claim. Reviewers spot-check items 1, 2, 10, 11 and 12 on every UI PR.
- If a PR cannot meet an item, say so in the PR body and link the follow-up; do not tick it.
- When the complexity count goes up with no removal, the justification goes in the PR body and the
  new number goes into `docs/UX-REVIEW.md`.
