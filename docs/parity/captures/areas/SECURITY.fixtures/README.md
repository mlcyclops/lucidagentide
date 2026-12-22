# SECURITY capture fixtures

Helpers for the SECURITY part manifests. Each part keeps its own files, prefixed with the part name. None of
them changes the harness or the product; they only write state the product itself reads.

The two part manifests are merged into `../SECURITY.manifest.json`, which is now edited directly; the two
generators below and `panel-run.sh` still name the part files and are kept as history.

- `panel-fleet-managed-config.json`: the policy for `SECURITY-MANAGED-FLEET` alone (`fleet.maxLanes` 1). The main
  managed policy sets `requireIsolation`, which refuses every Fleet spawn on a run without bwrap.

## bell (SECURITY.part-bell.manifest.json)

- `bell-gen-manifest.mjs` writes `../SECURITY.part-bell.manifest.json`. Edit entries here, not in the JSON.
  It prints the two entry lists: `RUN_A` (bell, goal, notifications, device login) and `RUN_B` (incidents,
  CUI first run).
- `bell-seed-incidents.ts <dataRoot>` records 7 incidents under `<dataRoot>/incidents` through the product's
  own `desktop/incident_store.ts` (`recordIncident`), with fixed times and fixed id suffixes so a manifest
  can name each notice (`#incidentNotice-<id>`). Newest first: unclean-shutdown (the startup incident),
  session-unrecoverable, leftover-processes, engine-unreachable recovered (shown at launch), then
  agent-child-failed, recovery-exhausted, engine-unreachable not-recovered (shown after a reload; the window
  shows at most 3 per load, `desktop/renderer/app.ts:14026-14029`).
- `bell-seed-watch.mjs <out> <port> <tmpdir>` runs beside a RUN_B capture. It waits for the run's engine
  snapshot (`<out>/.work/engine-snapshot`, taken once after priming), seeds the incidents into the
  snapshot's data root and removes `govconCui` from its settings; then it keeps removing `govconCui` from
  the live engine's `home/.omp/lucid-gui.json` until it is stopped. The harness answers the gov question
  ("No - standard use") at every launch, so an entry that reloads the page (`navigate "/"`) gets the
  first-run "Do you handle Government CUI?" dialog again. Settings are re-read per call
  (`desktop/settings_store.ts:41-44`, mtime memo), so the removal takes effect without a restart.

Run B (one run, ports 8046 and 9546):

```sh
OUT=/home/alex/laparity-captures/SECURITY/stills-bell TMPDIR=/home/alex/laparity-captures/SECURITY/tmp-bell
node docs/parity/captures/areas/SECURITY.fixtures/bell-seed-watch.mjs $OUT 8046 $TMPDIR > $OUT/../bell-watch.log 2>&1 &
env -u DISPLAY -u WAYLAND_DISPLAY TMPDIR=$TMPDIR node desktop/scripts/parity_capture/cli.mjs capture --side before \
  --backend electron --manifest docs/parity/captures/areas/SECURITY.part-bell.manifest.json --out $OUT --port 8046 --only <RUN_B>
kill %1
```

Run A is the same capture line with `--only <RUN_A>` and no watcher.

## panel (SECURITY.part-panel.manifest.json)

- `panel-gen.mjs` writes `../SECURITY.part-panel.manifest.json` (`node panel-gen.mjs` from this folder). Edit
  entries there, not in the JSON. Entries with a `prerequisite` are the managed-policy run; the rest are the
  normal run.
- `panel-run.sh normal|managed [--only ID,ID]` is the whole run: engine port 8040, Chromium 9540, out
  `/home/alex/laparity-captures/SECURITY/stills-panel` (override the base with `SECURITY_OUT`), TMPDIR
  `<base>/tmp-panel`. Both modes first write the `vendor-notes` fixture into TMPDIR.
- `vendor-notes` (written by `panel-run.sh` from printf escapes, so the repository holds no invisible
  characters): two markdown notes with zero-width and bidi-override characters. The `SECURITY-LIVE-*` entries
  import that folder as a knowledge graph ("+" > Knowledge > Add an Obsidian vault or folder > Home > Up > Up >
  vendor-notes). The KB scanner blocks both sources and each block is recorded by `recordBlock`
  (`desktop/dev.ts`, the `/api/kb/ingest-batch` route), which is what fills the Security panel's Live blocks.
  The folder must sit at `TMPDIR/vendor-notes`: the browser starts from the QA home
  `TMPDIR/lucid-qa-fleet-8040/home`. The headless engine has no DISPLAY, so `pickFolderNative` reports
  unsupported (`desktop/native_dialog.ts`, the headless check) and the in-app folder browser opens.
- `panel-managed-config.json`: the managed policy for the `SECURITY-MANAGED-*` entries (org "Acme Federal",
  asksageOnly, exec/egress/loop locks, requireIsolation, attachments off, org MCP catalog, browserRelay off,
  collab allowServe false, jobs allowExternalWake false, fleet.maxLanes 1, agentNames off). `start_qa_fleet.mjs`
  drops every `LUCID_*` variable before it starts the engine, so `LUCID_MANAGED_CONFIG` cannot carry it.
  `panel-run.sh managed` therefore runs the capture inside `unshare --user --map-root-user --mount` with an
  overlay on `/etc` (upper dir `<base>/ovl`) that adds `/etc/lucidagentide/managed-config.json` (0644, the
  POSIX tamper guard rejects group/world-writable files), then a nested `unshare --map-user=<uid>` so Chromium
  runs as the normal user. The host `/etc` is never written. Checked by hand: inside the namespace the file
  reads back mode 644 owned by the user and `/etc/hostname` still resolves.
