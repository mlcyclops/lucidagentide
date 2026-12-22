# Porting notes: the `skills_plugins` area

Source: `desktop/renderer/skills_dir.ts`, `skills.ts`, `desktop/skills_gov.ts`, the Skills
directory wiring in `desktop/renderer/app.ts` (`openSkills` through `runStudioCodify`), and later
`plugins_flyout.ts`, `plugin_catalog.ts`, `plugin_restore.ts`, `market_*.ts`, `pack_cta.ts`,
`import_progress.ts`. Rows are from `docs/parity/inventory.md` (PR #921), area PLUGINS. The
WORKSPACE area has no skills row for this module (WORKSPACE-403 is the workspace setup scaffold,
owned by `repo_git`).

## Rows taken, by PR of the chain

Most used screens first. Each PR stays under about 1,500 added lines.

| PR | Screen | Rows | Count |
|---|---|---|---|
| 1a | Skills model: governance rules, bundled corpus, directory rows, golden fixtures | (rows close in 1b) | 0 |
| 1b | Skills directory, inspect modal, Skill Studio | PLUGINS-417 to 427, 430 to 434, 436 to 444, 458 to 479 | 47 |
| 2 | Plugins drawer (`plugins_flyout.ts`), part 1 | PLUGINS-003, 006 to 010, 012 to 062, 064 to 075 | 69 |
| 3 | Plugins drawer, part 2; plugin tabs ask the shell for a web view rect (ADR-R002) | PLUGINS-076 to 146 | 71 |
| 4 | Plugin catalog (`plugin_catalog.ts`), part 1 | PLUGINS-147 to 224 | 78 |
| 5 | Plugin catalog, part 2 | PLUGINS-225 to 302 | 78 |
| 6 | Restore, market boot and gate, pack CTA, import progress | PLUGINS-303 to 311, 488, 490 to 494, 496, 498, 063 | 18 |
| 7 | Skill picker and active-skill chip, `.md` skill import | PLUGINS-429, 445 to 456 | 13 |

Rows: taken 374, done in PRs 1a and 1b: 47, left: 327. Not taken: 36 (8 owned by other areas, 28 engine rows). Total 410.

PR 7 needs a contract change first: the picker writes into the composer and reads the active
skill, which live in the `chat` area. `AreaCtx` has no way to hand text to another area. The
integration lead decides the seam (a `Requests` entry such as `insert_into_composer`).

PLUGINS-063 ("Request a quote") goes with PR 6. No add-on price is ever drawn.

## Rows not taken

| Rows | Why | Owner |
|---|---|---|
| PLUGINS-001, 416 | Rail buttons: the shell's rail already opens this overlay | `shell` |
| PLUGINS-002, 011 | Preview panel header button and its close coupling | `preview` |
| PLUGINS-004 | Visualize "Get more worlds" | `viz` |
| PLUGINS-005 | Release-cleanup toast action | `jobs` |
| PLUGINS-457 | Command palette entries | `shell` (palette) |
| PLUGINS-495 | Share panel sign-in | `repo_git` |
| PLUGINS-312, 313, 353 to 362, 383, 397, 399, 400, 414, 484 to 487, 489, 497, 499 to 503 | Engine modules (`desktop/plugins/*.ts`, `market_auth_*`, `checkout_*`, `addon_seam.ts`, `skill_publish.ts`, `main.ts`, `mxc_runtime.ts`): the engine stays TypeScript | engine |

## PRs 1a and 1b: what maps where

- `gov.rs`: `skills_gov.ts` (`Trust`, `SkillRoot`, `ROOT_ORDER`, `ROOT_LABEL`, `skillKey`,
  `rootRemovable`, `readinessChecklist`) and `TRUST_TIP` from `skills_dir.ts`. The three
  `SECRET_HINTS` regexes are hand-ported (no regex crate in `lucid-ui`).
- Not ported (ADR-R001 amendment 1, rule d): `rootTrust`, `trustEnableable`, `effectiveEnabled`.
  They decide trust and whether a skill may be enabled; the UI reads `trust` and `enableable`
  per skill from `/api/skills` instead. A missing or non-boolean `enableable` means not
  enableable. Engine follow-up: `listSkills()` in `desktop/skills_data.ts` must add
  `enableable: trustEnableable(trust)` to each row; until it does, every discovered skill shows
  locked in the Rust UI. The Electron renderer still computes it locally (`app.ts` skillRowsFrom).
- `bundled.rs` and the generated `bundled_table.rs`: `INSTALLED_SKILLS`, `installedSkills`,
  `taskProforma`. Regenerate with `bun native/fixtures/lucid-ui/skills_plugins/gen.ts` after
  editing skills.ts; the golden test fails until you do.
- `dir.rs`: `SkillView`, `SkillDirRow`, `skillRowsFrom`, the enable overrides
  (`setSkillEnabled`), grouping, `skillsDirSig`.
- Not ported yet: `syncNativeSkillOverrides` and `saveNativeSkillOverrides` (see "Deliberate
  differences").
- `json.rs`: `serde_json` helpers that read `{ ok, data }` envelopes the way `getData` and `post` do.
- `view.rs` (1b): the drawing of `renderSkillsDirectory`, `renderSkillInspect`,
  `renderStudioCandidate` and the two scrim modals.
- `mod.rs` (1b): `SkillsArea`, the engine calls and toasts of app.ts.

Golden fixtures: `native/fixtures/lucid-ui/skills_plugins/gen.ts` imports the real TS and writes
`tests/skills_plugins_golden/data.rs` (readiness 50 vectors, keys 14, proforma 4, `skillsDirSig`
8 with control characters and astral text).
Engine replies for the UI tests are in `replies/`, shaped like `desktop/skills_data.ts` and the
`/api/skills*` and `/api/skill-studio/*` handlers in `desktop/dev.ts`.

### Quirks kept

- The inspect modal runs the readiness checklist with an empty description, so "Description says
  what it does & when to use it" always fails there, even for a good description
  (`renderSkillInspect` passes `description: ""`).
- A re-scan reply without `trust` toasts `trust = undefined`.
- Skill Studio with a reply but no `model` reads `(model: undefined)`.
- Bundled and native built-in skills are two groups that both read "Built-in".
- The description check counts UTF-16 units after JS `trim()` (which strips U+FEFF and U+3000 but
  not U+0085). `\b` and the `i` flag in `SECRET_HINTS` are ASCII-only.
- `skillKey("builtin", "a~1~2")` is `builtin:a~1`; `x~` keeps its `~`. The namespace strip `/^.*\//` stops at a line terminator, so `"a\nb/c~1"` keeps its namespace (only `~1` goes).
- `taskProforma(0)` equals `taskProforma(1)`.
- Toggling a bundled skill never reaches the engine.

### Deliberate differences

- Enable overrides live in the area for the life of the window. The TS keeps them in
  `localStorage` (`lucid.skill-enabled`); the Rust app has no UI preference store yet.
- Switches of native built-in skills (root `builtin`) are refused with "Skill setting not changed",
  and the area never calls `POST /api/skills`. That route replaces the engine's whole map of
  disabled built-in skills (`lucid-skill-enabled.json`), and no reply carries the stored map, so a
  post from here would turn the user's other disabled skills back on. For the same reason a built-in
  skill that is off in the engine still reads "On" here. Engine follow-up: a read of
  `builtinSkillOverrides()`; then the switches can post the full map.
- A failed `/api/skills` call shows "Could not load skills: ..." over the bundled rows. The TS
  turns the failure into an empty list and shows nothing; a silent empty list hides an engine that
  is down.
- The inspect modal of an on-disk skill opens at once with "Loading..." while the engine answers;
  the TS waits for the answer before opening.
- The Remove confirmation is an inline bar in the directory, not a toast with actions: the kit's
  `ToastOpts` has no action buttons. It has no 8 second timeout.
- Icon buttons (Inspect, Re-scan, Remove, Close) show short words: the kit draws no SVG icons and
  egui's default fonts have none of the glyphs. Their accessible names are the TS `aria-label`s
  ("Inspect name"). Readiness marks read "ok:" and "no:" instead of check and cross glyphs.
- The toggle's accessible name is "On: name" or "Off: name" (role checkbox) so it says which skill
  it switches; the TS button reads only "On" or "Off".
- The SWR "repaint only on change" rule (`skillsDirSig` compared before `innerHTML`) has nothing to
  do in immediate mode. `dir_sig` is ported and pinned by the golden test for a later cache.

### Kit candidates

- Toast actions (`ToastOpts.actions`, the TS `actions: [{ label, kind, run }]`).
- A pill widget (`pill` in `view.rs`: exact-size painted label with a fill).
- A labeled multiline text field (the Studio body; `text_field` is single-line).
- App fonts: bundled descriptions use `→`, which egui's default fonts lack and draw as tofu.
- A box audit that skips boxes clipped by a scroll area or covered by a modal scrim; the tests
  filter them by hand today.

### Engine shapes used

| Call | Route (desktop/dev.ts) |
|---|---|
| `GET /api/skills` | `listSkills()` rows |
| `POST /api/skills/inspect` `{ name }` | `inspectSkill` |
| `POST /api/skills/rescan` `{ name }` | `rescanSkill` |
| `POST /api/skills/remove` `{ name }` | `removeSkill` |
| `POST /api/skill-studio/analyze` `{ window }` | `analyzeWork` |
| `POST /api/skill-studio/draft` `{ candidate }` | the import gate |
| `GET /api/build-info` | `creatorBuild` picks the bundled flavor |
