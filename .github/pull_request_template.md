## Summary

<!-- What changed and why. Increment ID and ADR number if any. -->

## Tests

<!-- The scoped tests you ran and the demo target, if any. -->

## Prompt bars

<!--
Required when this PR changes prompt-bar code: a file every bar shares, a line in a bar's module that uses the shared
attach or send helpers or the bar's own controls, or a Rust file of one bar's prompt box (the registry's `rust`)
(tools/prompt_bars.json, AGENTS.md invariant #13). A fix or feature
found on one bar is checked on every bar. Name each bar id with what this PR did for it, or why it is outside that bar's
goal, for example:  Prompt bars: composer, fleet-lane, worlds-panel, ask-lucid fixed; worlds-talk N/A (text only)
or write "Prompt bars: all" when the change covers each one. Run make demo-P-PROMPTBARS.1 for a change to attaching
or dictation.
-->

Prompt bars:

## UX review

<!--
Required when this PR touches desktop/renderer/** (not *.test.ts), desktop/*.html, mockups/**, or the Rust app's UI:
native/crates/{lucid-app,lucid-ui,lucid-ui-kit,lucid-webview}/src/** and native/crates/lucid-ui-kit/fonts/**
(not tests or *.md).
CI (tools/ux_pr_gate.ts) fails a UI PR until EVERY box below is checked. Full rules: docs/UX-PR-CHECKLIST.md.
Not a user-visible change (comments, refactor with identical output)? Delete the boxes and write one line,
outside this comment, of the form:  UX: N/A (the concrete reason)
On a Rust UI change the reason says that nothing visible changes ("no visible change: ..."). One that only names the
place ("Rust only, no desktop/renderer change") does not count.
Added lines in UI files must never contain an em dash (U+2014); the gate fails with file:line either way.
-->

- [ ] **Complexity budget**: a new control, card, rail button or overlay removes, merges or justifies one; new count stated below
- [ ] **Discoverability**: every button that opens a surface lands on the relevant section, in front of the current view
- [ ] **Z-order**: any new overlay declares its layer in the documented stack (docs/UX-REVIEW.md, "Overlay stack")
- [ ] **Text layout**: invariant #11 holds (one-line ellipsized labels, minmax(220px,1fr) or wider, no raw prose in a flex row)
- [ ] **No em dashes**: no U+2014 in any added string, comment or doc
- [ ] **Honest states**: empty, loading and error states say what is true (no wall of zeros, no fake success)
- [ ] **Keyboard and focus**: Esc closes, focus moves in and returns, every icon-only button has an accessible name
- [ ] **Light and dark themes**: checked in both
- [ ] **New-user path**: a first-run user can find and understand the change without reading docs
- [ ] **Served bytes**: ran `cd desktop && bun run build-renderer`, grepped a new marker in the served `/app.js` or `/styles.css`; screenshot or recording attached. Rust app: the changed screen seen in the built app (`cargo run -p lucid-app` from `native/`), a before and an after screenshot; there is no bundle to grep
- [ ] **Real-UI check**: drove the changed control with real input in every layout it lives in (docked, floating, narrow, wide); `elementFromPoint` proves it is on top; the check is kept as `desktop/scripts/demo_<id>.mjs`. Rust app: an `egui_kittest` test that presses and types with pointer and key events at positions in every layout (docked, floating; 940x600, 1320x860, 1920x1080, 2560x1440), proves the control is topmost at its center, presses Esc and failed once against the old behavior; kept in `native/crates/<crate>/tests/`
- [ ] **Spacing**: `auditBoxes` from `desktop/scripts/demo_p_spacing_1.mjs` passes on the changed surface in every layout (no touching boxes, stacked fields share a width, even card rhythm); Settings: `make demo-P-SPACING.1` against a QA instance. Rust app: `audit_harness` (`native/crates/lucid-ui-kit/src/audit.rs`, feature `kittest`) is clean on the changed surface at those sizes, light and dark

Complexity count after this PR (surface: before -> after):
