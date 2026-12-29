# Porting notes: the `skills_plugins` area

Source: `desktop/renderer/skills_dir.ts`, `skills.ts`, `desktop/skills_gov.ts`, the Skills
directory wiring in `desktop/renderer/app.ts` (`openSkills` through `runStudioCodify`), and later
`plugins_flyout.ts`, `plugin_catalog.ts`, `plugin_restore.ts`, `market_*.ts`, `pack_cta.ts`,
`import_progress.ts`. Rows are from `docs/parity/inventory.md` (PR #921), area PLUGINS. The
WORKSPACE area has no skills row for this module (WORKSPACE-403 is the workspace setup scaffold,
owned by `repo_git`).

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/renderer/import_progress.ts` | `e86b848bf531845beef985753d1abdd02d8bda9a` | `cbe4ca3dc8` |
| `desktop/renderer/market_auth.ts` | `c4b49cba3b84731a5c339d71c4347730634d46ea` | `cbe4ca3dc8` |
| `desktop/renderer/market_boot.ts` | `7652d59f27583f8164793c63fe9571b1e904db36` | `cbe4ca3dc8` |
| `desktop/renderer/pack_cta.ts` | `d91d39865544a964020942979f61aa14e2da2b7a` | `cbe4ca3dc8` |
| `desktop/renderer/plugin_catalog.ts` | `934dcc3327647011445eda93d9b526e3778fc36a` | `2dd7d47676` |
| `desktop/renderer/plugin_restore.ts` | `d670fb3f69577f4be2e59a37033effa50f1f3447` | `cbe4ca3dc8` |
| `desktop/renderer/plugins_flyout.ts` | `b393f7ecbe627ec11dc989eb23a3f4b54b938d1f` | `27ed8fd1d7` |
| `desktop/renderer/skills.ts` | `f14740a65becd3c27371e214952c30b20a2beca1` | `68d7c5ecf8` |
| `desktop/renderer/skills_dir.ts` | `3b4bf91a4580a24955680682e369f1ae47ae7677` | `951503efe6` |
| `desktop/skills_gov.ts` | `1a831c734602e1e9d914390fd2723e6a83ca6111` | `951503efe6` |
| `harness/market/entitlement.ts` | `b1ce91dc6c0c5f610cc82f7d76208d9e6bd8d70e` | `2dd7d47676` |

## Rows taken, by PR of the chain

Most used screens first. Each PR stays under about 1,500 added lines.

| PR | Layer | What |
|---|---|---|
| 1a | `port/ui-skills_plugins` | Skills model: governance rules, bundled corpus, directory rows, golden fixtures |
| 1b | `port/ui-skills_plugins-ui` | Skills directory, inspect modal, Skill Studio (47 rows) |
| 3 | `port/ui-skills_plugins-catalog` | Plugin catalog model (`plugin_catalog.ts`), generated tables, goldens |
| 4 | `port/ui-skills_plugins-restore` | Restore planning, store sign-in helpers, pack and import helpers (`plugin_restore.ts`, `market_*.ts`, `pack_cta.ts`, `import_progress.ts`), goldens |
| 5 | `port/ui-skills_plugins-drawer` | Plugins drawer: Premium and Free tabs, cards, sheets, license view; the overlay's Skills / Plugins switch |
| 6 | `port/ui-skills_plugins-installed` | Installed tab and Restore purchases |

Rows: taken 374. Done: 247 (47 in 1b, 200 in 3 to 6). Left: 127, each with its reason in "Row status" below (13 of them need a composer seam, most of the rest a store seam). Not taken: 36 (8 owned by other areas, 28 engine rows). Total 410.

Seams the left rows wait for (each needs an ADR from the integration lead):
- Store: sign-in, entitlements, checkout, credits, government access. The drawer acts as the renderer's `nullProvider` (signed out) and a store action toasts "Store not available yet".
- Web view (ADR-R002): a running plugin's Preview tab. Open toasts "Plugin tabs are not in the Rust app yet" after the engine started it.
- File picker and download: private `.lplugin.zip` install, world file import and export.
- Composer: the skill picker and active-skill chip write into the `chat` area.
- Storage: repairs-seen marker and the restore given-up list live for the session only.
- Kit: toast actions (Retry, Sign in, OK).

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
- Not in this UI crate (ADR-R001 item 8): `rootTrust`, `trustEnableable`, `effectiveEnabled`.
  They decide trust and whether a skill may be enabled, so they move with the engine (amendment 3); the UI reads `trust` and `enableable`
  per skill from `/api/skills` instead. A missing or non-boolean `enableable` means not
  enableable. `listSkills()` in `desktop/skills_data.ts` sends `trustEnableable(trust)` on each
  row. The Electron renderer still computes it locally (`app.ts` skillRowsFrom).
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
- A skill the engine marks `scanAgain` (scanned before, but the verdict names no content or other
  content) says on its pill and inspect card that it has to be scanned again (`SCAN_AGAIN_TIP`),
  where the TS says "Not yet scanned" of every `untrusted` one.
- A Codify that gets no answer (the engine is away, the call fails) toasts "Not saved: name" with
  why. The TS calls that draft flagged by the scanner.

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

## PRs 3 to 6: what maps where

- `catalog/`: `plugin_catalog.ts`, tables generated by `native/fixtures/lucid-ui/skills_plugins/catalog/gen.ts`.
- `restore.rs`, `market.rs`: `plugin_restore.ts`, `pack_cta.ts`, `import_progress.ts`, the pure parts of `market_boot.ts` and `market_auth.ts`.
- `plugins/mod.rs`, `plugins/view.rs`: `plugins_flyout.ts` Premium and Free tabs and sheets.
- `plugins/installed.rs`: the Installed tab and `restorePurchases`.
- `mod.rs`: the overlay's Skills / Plugins switch. The original opens the drawer from the Preview header and the skills directory from the rail; the Rust app has one overlay for this area, so the two are tabs of it. The drawer's anchoring to the Preview panel's edge and its close coupling with other right-edge surfaces (rows marked "host anchoring") do not port.

### Quirks kept (PRs 3 to 6)

- JS truthiness: an empty string counts as absent for expiry, credit, version and `seenAt` fields.
- Version parts parse as JS `Number`; `parse_cage_or_uei` uppercases with full Unicode rules before its ASCII check ("ßbcd" becomes "SSBCD").
- The auth callback (`exp`, `token`, accepted URL forms) is read as in the original.
- A failed `GET /api/plugins` reads as "No plugins are installed yet." (`list?.plugins ?? []`).
- A manual restore always posts the engine restore pass, even with nothing broken.
- Add-on Remove opens the sheet only for a privately installed package.
- An unreadable license falls back to the published license in the browser.

### Deliberate differences (PRs 3 to 6)

- No add-on price is drawn anywhere (owner rule). `price_label` is ported and golden-tested only. The Premium intro drops its clause about prices on the cards.
- Cards show the bundled webp posters (compiled in); the video loops do not play.
- A `GET /api/plugins` without a list says so and keeps the last rows; stricter than the original.
- Install from file uses the app's file picker (PLUGINS-117, 127 to 133); the success toast has no Open button.
- The tier tabs stand 6 px apart (3 in the CSS) for the kit's box audit.
- `localeCompare` is a small comparator that matches every golden vector, not full ICU.
- `market.rs` has a minimal URL parser (no `url` dependency): no IDNA, no path percent-encoding.
- Footer buttons carry the card name in their accessible name ("Sign in to buy: Patron Class").

### Kit candidates (PRs 3 to 6)

- Toast actions and a dismiss handle.
- `pill` (now in this area's `view.rs` and `plugins/view.rs`).
- `text_field` with a placeholder hint; a button with a separate accessible name.

## Row status (PRs 3 to 6)

Every row taken after PR 1b, one line each: done with the test that exercises it, or left with the reason.

| Row | Status | Test or reason |
|---|---|---|
| PLUGINS-003 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-006 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-007 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-008 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-009 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-010 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-012 | done | opens_on_premium_with_its_sections_and_refreshes_every_open (text only, no icon) |
| PLUGINS-013 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-014 | done | arrow_keys_move_between_tabs_and_wrap |
| PLUGINS-015 | done | opens_on_premium_with_its_sections_and_refreshes_every_open (tab switch; body is InstalledTab::ui) |
| PLUGINS-016 | done | arrow_keys_move_between_tabs_and_wrap |
| PLUGINS-017 | done | arrow_keys_move_between_tabs_and_wrap |
| PLUGINS-018 | done | search_filters_and_says_when_nothing_matches |
| PLUGINS-019 | done | search_filters_and_says_when_nothing_matches |
| PLUGINS-020 | done | opens_on_premium_with_its_sections_and_refreshes_every_open (Close plugins) |
| PLUGINS-021 | done | escape_closes_the_sheet_first_then_the_drawer |
| PLUGINS-022 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-023 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-024 | left | host anchoring/layering/focus is the area mod.rs's (lead); drawer exposes open/close/is_open |
| PLUGINS-025 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-026 | left | webp posters and loops do not port (no image decoding); generated poster painted instead |
| PLUGINS-027 | left | deliberate difference: a painted tile with the name's first letter, not the glyph, gradient and ring poster |
| PLUGINS-028 | left | webp posters and loops do not port (no image decoding); generated poster painted instead |
| PLUGINS-029 | left | webp posters and loops do not port (no image decoding); generated poster painted instead |
| PLUGINS-030 | done | premium_sections_in_order_and_the_lede_links_the_license |
| PLUGINS-031 | done | premium_sections_in_order_and_the_lede_links_the_license |
| PLUGINS-032 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-033 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-034 | done | worlds_fold_to_two_rows_and_unfold (scroll-back on fold not ported) |
| PLUGINS-035 | left | needs a file picker seam (Import world file hidden, as TS when worldImport absent) |
| PLUGINS-036 | left | needs a file picker seam (Import world file hidden, as TS when worldImport absent) |
| PLUGINS-037 | left | needs a file picker seam (Import world file hidden, as TS when worldImport absent) |
| PLUGINS-038 | left | needs a file picker seam (Import world file hidden, as TS when worldImport absent) |
| PLUGINS-039 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-040 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-041 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-042 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-043 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-044 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-045 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-046 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-047 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-048 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-049 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-050 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-051 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-052 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-053 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-054 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-055 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-056 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-057 | done | link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-058 | done | link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-059 | left | owner rule: no price is ever drawn (own_subscription_and_coming_soon_and_no_price_anywhere asserts it) |
| PLUGINS-060 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) (owned_pack_meta wired, unreachable signed out) |
| PLUGINS-061 | done | license_terms_on_a_card_not_installed_opens_the_published_license |
| PLUGINS-062 | done | escape_closes_the_sheet_first_then_the_drawer |
| PLUGINS-063 | left | a PluginDrawer card control; not in my slice |
| PLUGINS-064 | left | needs a download seam (Export) |
| PLUGINS-065 | done | addon_install_failures_say_why (card notes) |
| PLUGINS-066 | done | link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-067 | done | own_subscription_and_coming_soon_and_no_price_anywhere |
| PLUGINS-068 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-069 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-070 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-071 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-072 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-073 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-074 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-075 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-076 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-077 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-078 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-079 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-080 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-081 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-082 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-083 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-084 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-085 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-086 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-087 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-088 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-089 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-090 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-091 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-092 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-093 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-094 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-095 | done | open_starts_an_installed_app_and_says_tabs_are_not_here (preview tab: needs the ADR-R002 web view seam, toast instead) |
| PLUGINS-096 | done | an_installed_world_points_to_visualize (fallback toast; no openWorld seam) |
| PLUGINS-097 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-098 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-099 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-100 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-101 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links (text only, no icon) |
| PLUGINS-102 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-103 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-104 | done | addon_checks_then_installs_with_a_note_and_toast |
| PLUGINS-105 | done | addon_not_in_this_build_explains |
| PLUGINS-106 | done | addon_not_in_this_build_explains |
| PLUGINS-107 | done | addon_checks_then_installs_with_a_note_and_toast |
| PLUGINS-108 | done | addon_update_shows_both_versions |
| PLUGINS-109 | done | addon_checks_then_installs_with_a_note_and_toast |
| PLUGINS-110 | done | addon_install_failures_say_why |
| PLUGINS-111 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start (page: web view seam, toast) |
| PLUGINS-112 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start (page: web view seam, toast) |
| PLUGINS-113 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start (page: web view seam, toast) |
| PLUGINS-114 | done | addon_remove_sheet_uninstalls_keeping_data_unless_ticked (136 failure note untested) |
| PLUGINS-115 | done | installed_cards_show_kind_chip_description_and_state |
| PLUGINS-116 | done | manual_restore_all_clear_and_engine_down |
| PLUGINS-117 | left | needs a file picker seam |
| PLUGINS-118 | done | empty_and_no_match_states |
| PLUGINS-119 | done | empty_and_no_match_states |
| PLUGINS-120 | done | installed_cards_show_kind_chip_description_and_state (+ evidence_120_*) |
| PLUGINS-121 | done | installed_cards_show_kind_chip_description_and_state (generated poster tile, green/cyan/amber; no webp loops, by decision) |
| PLUGINS-122 | done | installed_cards_show_kind_chip_description_and_state |
| PLUGINS-123 | done | installed_cards_show_kind_chip_description_and_state |
| PLUGINS-124 | done | open_starts_the_plugin_and_says_tabs_are_missing (start, then the "Plugin tabs are not in the Rust app yet" toast; the Preview tab itself needs the ADR-R002 web view seam) |
| PLUGINS-125 | done | installed_cards_show_kind_chip_description_and_state, world_open_points_at_visualize (Version, Open in Visualize with the TS fallback toast; Export left: needs a download seam) |
| PLUGINS-126 | done | remove_sheet_keeps_or_deletes_data |
| PLUGINS-127 | left | needs a file picker seam |
| PLUGINS-128 | left | needs a file picker seam |
| PLUGINS-129 | left | needs a file picker seam |
| PLUGINS-130 | left | needs a file picker seam |
| PLUGINS-131 | left | needs a file picker seam |
| PLUGINS-132 | left | needs a file picker seam |
| PLUGINS-133 | left | needs a file picker seam |
| PLUGINS-134 | done | remove_sheet_keeps_or_deletes_data (+ evidence_134_*) |
| PLUGINS-135 | done | remove_sheet_keeps_or_deletes_data |
| PLUGINS-136 | done | remove_sheet_keeps_or_deletes_data, remove_failure_is_a_card_note |
| PLUGINS-137 | done | automatic_restore_reports_pending_and_not_in_store_once, an_automatic_restore_reports_while_premium_is_on_screen |
| PLUGINS-138 | done | engine_repairs_are_announced_once, drained on any tab (once per session: no storage seam) |
| PLUGINS-139 | left | needs a store seam (ADR to write); never reachable without entitlement |
| PLUGINS-140 | left | needs a store seam (ADR to write); never reachable without an entitlement answer |
| PLUGINS-141 | done | automatic_restore_reports_pending_and_not_in_store_once, an_automatic_restore_reports_while_premium_is_on_screen |
| PLUGINS-142 | left | toast shows and is not stacked (tested in automatic_restore_reports_pending_and_not_in_store_once), but Sign in and Retry actions need kit toast actions and a store seam |
| PLUGINS-143 | done | manual_restore_all_clear_and_engine_down |
| PLUGINS-144 | done | manual_restore_all_clear_and_engine_down |
| PLUGINS-145 | left | needs a store seam (ADR to write): there is no sign-in |
| PLUGINS-146 | left | needs a Visualize worlds-pending seam (AreaCtx has no cross-area channel) |
| PLUGINS-147 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-148 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-149 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-150 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-151 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-152 | done | every_catalog_card_draws_with_its_action; request_a_quote_opens_the_quote_page |
| PLUGINS-153 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-154 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-155 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-156 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-157 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-158 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-159 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-160 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-161 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-162 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-163 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-164 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-165 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-166 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-167 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-168 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-169 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-170 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-171 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-172 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-173 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-174 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-175 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-176 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-177 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-178 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-179 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-180 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-181 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-182 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-183 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-184 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-185 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-186 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-187 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-188 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-189 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-190 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-191 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-192 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-193 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-194 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-195 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-196 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-197 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-198 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-199 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-200 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-201 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-202 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-203 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-204 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-205 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-206 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-207 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-208 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-209 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-210 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-211 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-212 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-213 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-214 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-215 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-216 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-217 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-218 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-219 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-220 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-221 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-222 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-223 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-224 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-225 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-226 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule); link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-227 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-228 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-229 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule); link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-230 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule); link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-231 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-232 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-233 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-234 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-235 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-236 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-237 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-238 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-239 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-240 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-241 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-242 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-243 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-244 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-245 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-246 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-247 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-248 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-249 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule) |
| PLUGINS-250 | left | webp posters and loops do not port; generated poster painted instead |
| PLUGINS-251 | left | poster is painted (no accesskit node); evidence PLUGINS-030/098 only |
| PLUGINS-252 | done | premium_sections_in_order_and_the_lede_links_the_license |
| PLUGINS-253 | left | owner rule: no price drawn (every_catalog_card_draws_with_its_action asserts no $) |
| PLUGINS-254 | done | request_a_quote_opens_the_quote_page |
| PLUGINS-255 | done | premium_sections_in_order_and_the_lede_links_the_license |
| PLUGINS-256 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-257 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-258 | done | search_filters_and_says_when_nothing_matches |
| PLUGINS-259 | done | free_tab_lists_sorted_cards_with_chips_downloads_and_links |
| PLUGINS-260 | done | opens_on_premium_with_its_sections_and_refreshes_every_open |
| PLUGINS-261 | done | decide_card_action_matches_ts (store card with a private copy) + provenance_and_store_version_match_ts |
| PLUGINS-262 | left | Installed tab chips: InstalledTab's by agreed split |
| PLUGINS-263 | left | Installed tab chips: InstalledTab's by agreed split |
| PLUGINS-264 | left | Installed tab chips: InstalledTab's by agreed split |
| PLUGINS-265 | left | GATE_TEXT wording: CatalogModel's golden; drawer shows it via gate_text (addon_install_failures_say_why proves the path) |
| PLUGINS-266 | left | GATE_TEXT wording: CatalogModel's golden; drawer shows it via gate_text (addon_install_failures_say_why proves the path) |
| PLUGINS-267 | left | GATE_TEXT wording: CatalogModel's golden; drawer shows it via gate_text (addon_install_failures_say_why proves the path) |
| PLUGINS-268 | left | GATE_TEXT wording: CatalogModel's golden; drawer shows it via gate_text (addon_install_failures_say_why proves the path) |
| PLUGINS-269 | done | addon_install_failures_say_why |
| PLUGINS-270 | left | GATE_TEXT wording: CatalogModel's golden; drawer shows it via gate_text (addon_install_failures_say_why proves the path) |
| PLUGINS-271 | left | GATE_TEXT wording: CatalogModel's golden; drawer shows it via gate_text (addon_install_failures_say_why proves the path) |
| PLUGINS-272 | done | is_newer_version_matches_ts |
| PLUGINS-273 | done | every_catalog_card_draws_with_its_action (price slot empty by owner rule); link_out_cards_visit_the_partner_and_say_whose_it_is |
| PLUGINS-274 | done | own_subscription_and_coming_soon_and_no_price_anywhere |
| PLUGINS-275 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) (premium Installing needs an entitled install) |
| PLUGINS-276 | done | store_presses_say_the_store_is_not_here_yet |
| PLUGINS-277 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-278 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-279 | done | open_starts_an_installed_app_and_says_tabs_are_not_here |
| PLUGINS-280 | done | an_installed_world_points_to_visualize |
| PLUGINS-281 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-282 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-283 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-284 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-285 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-286 | done | sponsor_credits_matches_ts |
| PLUGINS-287 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-288 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-289 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) |
| PLUGINS-290 | done | addon_checks_then_installs_with_a_note_and_toast |
| PLUGINS-291 | done | addon_not_in_this_build_explains |
| PLUGINS-292 | done | addon_checks_then_installs_with_a_note_and_toast |
| PLUGINS-293 | done | addon_shows_installing_while_it_installs |
| PLUGINS-294 | done | addon_remove_sheet_uninstalls_keeping_data_unless_ticked |
| PLUGINS-295 | done | addon_update_shows_both_versions |
| PLUGINS-296 | left | needs the ADR-R002 web view seam (toast instead) |
| PLUGINS-297 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start |
| PLUGINS-298 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start |
| PLUGINS-299 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start |
| PLUGINS-300 | done | addon_open_shows_its_running_sheet_or_why_it_did_not_start |
| PLUGINS-301 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) (gov form; parse_cage_or_uei golden is CatalogModel's) |
| PLUGINS-302 | left | needs a store seam (ADR to write); press shows the store toast (store_presses_say_the_store_is_not_here_yet) (gov form; parse_cage_or_uei golden is CatalogModel's) |
| PLUGINS-303 | done | automatic_restore_reports_pending_and_not_in_store_once (UI side, nullProvider path; full plan in RestoreMarketModel goldens) |
| PLUGINS-304 | left | needs a store seam (ADR to write); copy golden in RestoreMarketModel |
| PLUGINS-305 | done | engine_repairs_are_announced_once |
| PLUGINS-306 | left | needs a store seam (ADR to write): signed-out copy is never chosen because nullProvider is unconfigured (offline wins) |
| PLUGINS-307 | done | an_automatic_restore_reports_while_premium_is_on_screen (Retry action left: kit toast has no actions) |
| PLUGINS-308 | left | needs a store seam (ADR to write) |
| PLUGINS-309 | done | automatic_restore_reports_pending_and_not_in_store_once, an_automatic_restore_reports_while_premium_is_on_screen |
| PLUGINS-310 | done | automatic_restore_reports_pending_and_not_in_store_once (session memory, not localStorage) |
| PLUGINS-311 | done | automatic_restore_reports_pending_and_not_in_store_once (single name; multi-name lists golden in RestoreMarketModel) |
| PLUGINS-429 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-445 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-446 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-447 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-448 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-449 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-450 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-451 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-452 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-453 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-454 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-455 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-456 | left | needs a composer seam in AreaCtx (the picker writes into the chat composer and reads the active skill) |
| PLUGINS-488 | left | build_sign_in_url golden-tested (market_boot_matches_ts); opening sign-in needs a store seam (ADR to write) |
| PLUGINS-490 | left | choose_market_mode golden-tested; the Rust app shows the fixed "Store not available yet" toast instead (lead decision) |
| PLUGINS-491 | left | need a store seam (ADR to write); no pure part in my slice |
| PLUGINS-492 | left | need a store seam (ADR to write); no pure part in my slice |
| PLUGINS-493 | left | it is the drawer's signed-out behaviour (PluginDrawer), not covered by my goldens |
| PLUGINS-494 | left | need a store seam (ADR to write); no pure part in my slice |
| PLUGINS-496 | left | need a store seam (ADR to write); no pure part in my slice |
| PLUGINS-498 | left | need a store seam (ADR to write); no pure part in my slice |
