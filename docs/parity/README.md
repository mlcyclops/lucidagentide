# Parity gate for the Rust desktop app

`staging/rust-integration` replaces the Electron desktop app with a native Rust app (ADR-R001 in `DECISIONS.md`).
Its pull request into `master` stays a draft, and is not merged, until the parity table says the Rust app does
everything the Electron app does.

## The rule

The pull request is ready for review when every row of `docs/parity/inventory/` has status `parity`,
`retired` or `deferred`, and every `parity` row reads `yes` (or `n/a`) for Windows, macOS and Linux, all at one
commit of `staging/rust-integration`. A person marks it ready. Nobody working on the port merges it.

After the merge users get both apps: the Rust app, and the Electron app, which keeps shipping next to it until
every `deferred` row is ported or retired (ADR-R004). Both apps must be able to run at the same time before the
merge (ADR-R004 item 8).

## Files

| File | Holds | Owner |
| --- | --- | --- |
| `docs/parity/README.md` | this gate | integration lead |
| `docs/parity/inventory/<AREA>.md` | one row per user-visible function of the Electron app, one file per area | parity lead |
| `docs/parity/modules.md` | the engine modules under `desktop/` that do not touch omp, and the crate each goes to | core lead |
| `docs/parity/plan.md` | every area of `desktop/` mapped to a crate, a host and a port order, with the files each unit owns | integration lead |
| `docs/parity/evidence/` | before and after captures, named by row id | parity lead (before), the unit that ports the row (after) |

## Inventory rows

One row is one thing a user can do or see: a screen, a dialog, a control, a shortcut, a setting, an installer
or updater behavior, a launch argument. Rows are grouped by area and numbered within it (`SHELL-001`,
`FLEET-014`). A row is written from the Electron source at a named `master` commit and cites the file and line.

| Column | Content |
| --- | --- |
| ID | area prefix and number; never reused |
| Function | what the user does or sees, in one line |
| Electron location | file and line in `desktop/` |
| Rust equivalent | crate, file and line, and the test that covers it |
| Status | `parity`, `partial` (say what is missing), `missing`, `retired`, or `deferred` (name the decision) |
| Windows, macOS, Linux | `yes`, `no`, `n/a` (by design), or `untested` (code exists, no test or CI run on that OS) |

Status meanings:

- `parity`: same function, in the same place, with the same effect. A deliberate difference counts as parity
  only when an ADR in the R series accepts it and the row names that ADR.
- `partial`: some of it works. The row says what does not.
- `missing`: nothing in the Rust app yet.
- `retired`: an ADR removes the function. The row names the ADR.
- `deferred`: the function stays in the product but its port waits until after this merge, written
  `deferred (ADR-R00N)`. An ADR names the areas it covers (ADR-R004: Agent Worlds and the purchase of them,
  visualizations, games and trainer, owner 2026-12-22; the provider plan guides stay in the gate). Deferred rows do not count against the gate; the Electron app keeps serving them
  until a later port moves them back to `missing`.

`untested` is not `yes`. A row with code and no CI run on an OS does not count toward the gate on that OS.

The inventory is the folder [`inventory/`](inventory/), one `<AREA>.md` per area, so units porting different areas never edit the same file. Check it and print the totals with `bun tools/parity_inventory_check.ts`.

How to read it (rows written from the source in `desktop/` at `master` 83896e85):

- Rows are grouped by area and numbered within it. The Electron location cell starts with the kind of thing the
  row is (view, panel, menu, setting, shortcut, dialog, control, background, cli, install), then how a user
  reaches it from a fresh window, then the file and line.
- `desktop/renderer/app.ts` is 23,285 lines and wires most of the window, so it has four areas of its own, split
  by line range: APPA (1 to 5900), APPB (5901 to 11700), APPC (11701 to 17500), APPD (17501 to 23285). The other
  areas were written from the modules those lines call into. A control can therefore appear twice, once where
  `app.ts` wires it and once in the area of its module. Both rows stay until the port of that control closes them
  together.
- Every row starts as `missing` with `no` on each OS. COLLAB rows that `native/lucid-relay` serves read
  `untested`: no CI run on this branch covers that crate.

## Evidence

Every row that reaches `parity` or `partial` gets a before capture of the Electron app and an after capture of
the Rust app showing the same steps, stored as `docs/parity/evidence/<ID>-before.*` and `<ID>-after.*`. The
pull request body links a side-by-side video per area. Rows that cannot be filmed (installer signing, the
updater feed) show the command and its output instead.

## Counting

`cargo xtask parity` reads `inventory/`, prints the counts per status and per OS, and exits non-zero while
the gate is not met. CI runs it on every push to staging and posts the counts; the pull request body repeats
them with the commit they were taken at.

## Keeping up with master

`master` keeps shipping the Electron app. `staging/rust-integration` takes it by `git merge origin/master`,
never by rebase. After each merge the parity lead diffs `desktop/` between the two `master` commits and adds or
updates the rows the change touches, so a feature that shipped during the port cannot be lost by the switch.

## What the gate does not cover

The engine (`desktop/dev.ts` and the modules listed under "Stays in TypeScript" in `modules.md`, by ADR-R001
amendment 1) stays TypeScript on Bun and is not a row. The Rust app talks to it over the same loopback HTTP API as the Electron renderer. Herd, the relay and
the lane holder are separate programs and are out of scope.
