# WORKSPACE part C fixtures (rows 232-365)

Part C's entries (`../../WORKSPACE.part-C.manifest.json`) point the QA app at git repositories outside the QA
engine's temp folder, because the engine wipes `/tmp/lucid-qa-fleet-<port>/` at every start. The repos are built
by `make_fixtures.sh` under `/home/alex/laparity-captures/WORKSPACE/fixtures/`. That path is written into the
manifest. `WORKSPACE-FOLDER-BROWSER` also clicks through it one folder at a time, so moving it means editing both
scripts.

## Commands

```sh
cd /home/alex/projects/personal/lucidagentide-wt/parity-captures
bash docs/parity/captures/areas/WORKSPACE.fixtures/part-C/make_fixtures.sh       # before EVERY capture run
node docs/parity/captures/areas/WORKSPACE.fixtures/part-C/gen_manifest.mjs       # only after editing the generator
node desktop/scripts/parity_capture/cli.mjs validate --manifest docs/parity/captures/areas/WORKSPACE.part-C.manifest.json
env -u DISPLAY -u WAYLAND_DISPLAY /tmp/ws_run.sh /home/alex/laparity-captures/WORKSPACE/stills-C \
  "$PWD/docs/parity/captures/areas/WORKSPACE.part-C.manifest.json" [--only ID,ID]
```

Rebuild the fixtures before every run, `--only` runs included. A `WORKSPACE-COMMIT-MANY` walk really commits into
`commit-many`, and a `WORKSPACE-COMMIT-HOOK` walk leaves a remembered hook failure only in the engine, not on disk.
The script deletes and recreates every fixture, so a rerun starts from the same state.

`env -u DISPLAY -u WAYLAND_DISPLAY` matters. Without a display the engine finds no zenity or kdialog dialog and the
renderer falls back to the in-app folder browser (`desktop/native_dialog.ts`, `linuxPick`: `if (!process.env.DISPLAY
&& !process.env.WAYLAND_DISPLAY) return { supported: false ... }`).

## What each fixture is for

| Folder | State | Used by |
| --- | --- | --- |
| `commit-hook/` | 3 staged files; `.git/hooks/pre-commit` prints 230 lines and exits 1 | WORKSPACE-COMMIT-HOOK (hook output keeps the last 200 lines, so "[30 earlier lines not shown]" appears) |
| `commit-clean/` | nothing staged, sample hooks removed | WORKSPACE-COMMIT-EMPTY |
| `commit-many/` | 205 staged files, staged diff of about 149,000 characters, no hooks | WORKSPACE-COMMIT-MANY ("and 5 more", the 40,000-character draft note, a successful commit) |
| `sample-api/` | branch `feature/rate-limit`, origin `https://github.com/acme/sample-api.git`, upstream set in config | WORKSPACE-REPO-CHIP, WORKSPACE-REPO-PICKER, WORKSPACE-REPORTS-REPOS (added as a report repo) |
| `browse/` | `alpha/`, `beta-repo/` (git), `empty/`, `.hidden-cache/` | WORKSPACE-FOLDER-BROWSER |
| `Dropbox/synced-app/` | `.env` (git-ignored) with fake GITHUB_TOKEN, GITLAB_TOKEN, AZURE_DEVOPS_EXT_PAT values; the `Dropbox` path segment makes it a synced folder (`desktop/synced_path.ts`, SYNCED_SEGMENTS) | WORKSPACE-VAULTENV-SYNCED |

No remote is ever contacted. The GitHub remote of `sample-api` is only read from `.git/config`. The `.env` values
are placeholders (`example-not-a-real-token-...`). Every repo gets a local `user.name` and `user.email`, because
the QA engine's HOME is a temp folder with no git identity, and without one the engine's `git commit` would fail.

## How the entries reach these folders

- Fleet agents: Fleet > `Agent` > the Folder field (`The folder this agent works in`, `[data-spawn-cwd]`) is a
  text input. The walk clears it, types the fixture path and presses Spawn, then waits up to 60 s for the card's
  `Review and commit this agent's changes` button (`desktop/renderer/fleet_grid.ts:2676-2700`, `:1653`).
- Main's workspace: the sidebar workspace bar opens Settings at the Workspace card. The walk types into `#wsPath`
  (label "Folder path", placeholder "e.g. ~/projects/my-app") and presses `Open` (`#wsSet`), which calls
  applyWorkspace (`desktop/renderer/app.ts:13787-13791`, `:20554`).
- Report repos: the Reports panel's `#rpRepoAdd` field plus `Add` (`desktop/renderer/app.ts:17306-17322`).
