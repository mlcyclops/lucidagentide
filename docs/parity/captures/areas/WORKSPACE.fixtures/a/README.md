# WORKSPACE part A fixtures (rows WORKSPACE-001 to 136)

Files the Preview panel opens through its path field in `WORKSPACE.part-A.manifest.json`. Nothing here is served
by the app on its own; each entry types an absolute path into "Open a local file" and presses Open.

## Before a capture

```sh
cd <repo root>
bash docs/parity/captures/areas/WORKSPACE.fixtures/a/setup.sh            # big logs + stand-in Electron binary
node docs/parity/captures/areas/WORKSPACE.fixtures/gen-part-A.mjs        # writes absolute paths of THIS checkout
node desktop/scripts/parity_capture/cli.mjs validate --manifest docs/parity/captures/areas/WORKSPACE.part-A.manifest.json
```

`setup.sh` makes `big/big.log` (1.5 MB), `big/huge.log` (6 MB) and
`electron-app/node_modules/electron/dist/electron` (a `#!/bin/sh` that exits 0; node_modules is gitignored).

`WORKSPACE-A-PREVIEW-FRESH` needs `live/live.html` changing on disk during its walk. Start the writer first and
stop it afterwards:

```sh
bash docs/parity/captures/areas/WORKSPACE.fixtures/a/live/writer.sh 900 &   # rewrites live/live.html every 2 s for 900 s
kill %1
```

`WORKSPACE-A-AGENT-HTML-WRITE` and `WORKSPACE-A-AGENT-MD-WRITE` need no fixture: they prompt the QA engine's fake
agent, whose scripts `07_penalty_shootout_game.json` (creates `games/penalty-shootout/index.html`, materialized by
`start_qa_fleet.mjs:86-94`) and `08_release_notes.json` (creates `docs/releases/2.4.0.md`) do the writes.

## What each folder shows

| Folder | Entry | Rows |
| --- | --- | --- |
| `app/` (+ `outside.js` one level up) | PREVIEW-APP, PATH-FORMS, BLANK-NOTICE, SHOT-BROWSER | 086, 101-105, 109, 135, 049 |
| `cdn/` | PREVIEW-BLOCKED | 088, 106-108 |
| `sandbox/` | PREVIEW-SANDBOX | 087-089 |
| `broken/` | PREVIEW-SCRIPT-ERROR | 111, 112 |
| `blank/` | PREVIEW-BLANK-NOTICE | 117, 123-125 |
| `electron-app/`, `electron-noruntime/` | PREVIEW-ELECTRON, PREVIEW-ELECTRON-NORUNTIME | 118-121, 126, 127 |
| `docs/notes.md` | PREVIEW-MARKDOWN | 094, 095 |
| `kinds/` | PREVIEW-KINDS, PREVIEW-LIMITS | 090, 096, 099 |
| `big/` | PREVIEW-LIMITS | 097, 098 |
| `links/` | PREVIEW-LINKS | 113-116 |
| `space dir/` | PREVIEW-PATH-FORMS | 134 |
| `live/` | PREVIEW-FRESH | 100 |

Keep `blank/` and `a/` itself free of a `package.json`: Electron detection looks in the file's folder and its parent
(`desktop/preview_electron.ts:58`), and `blank/` must read as a plain page that rendered nothing.

Clicks inside the preview frame use `at` fractions of the frame box (the banner × near the top right, the link row
near the top). They were never run; check the first still of each and move the fractions if the panel width differs.
