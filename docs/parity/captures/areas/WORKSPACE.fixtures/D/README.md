# Fixtures for WORKSPACE part D (rows 366-491)

`WORKSPACE.part-D.manifest.json` types absolute paths under `/home/alex/laparity-captures/WORKSPACE/fixtures/D` and
clones from `http://127.0.0.1:18431`. Both must exist before a run.

## Before every run

```sh
mkdir -p /home/alex/laparity-captures/WORKSPACE/fixtures/D
cp docs/parity/captures/areas/WORKSPACE.fixtures/D/{reset.sh,gitserve.mjs} /home/alex/laparity-captures/WORKSPACE/fixtures/D/
bash /home/alex/laparity-captures/WORKSPACE/fixtures/D/reset.sh       # rebuild every fixture from scratch
node /home/alex/laparity-captures/WORKSPACE/fixtures/D/gitserve.mjs 18431 &   # keep it up for the whole run
```

Run `reset.sh` again before every capture. Several entries write into the fixtures (Scan and set up writes AGENTS.md into
`storefront-scan`, the purpose flow writes into `empty-app`), and a folder that already holds AGENTS.md never shows the
setup offer again. Commits use fixed author dates, so the storefront HEAD is always `aa1ec68`; the worktree caption
names that sha.

Run the capture with `env -u DISPLAY -u WAYLAND_DISPLAY`. With a display, the engine's folder pick
(`desktop/native_dialog.ts:237-248`) starts zenity on the owner's desktop instead of the in-app folder browser these
entries click through.

## What reset.sh builds

| Folder | Used by | Why |
| --- | --- | --- |
| `storefront/` | switch, recents, repo chip, Fleet chips, Find repos | Next/React TS project, `origin` is `https://github.com/acme-labs/storefront.git` (a hosted push target, so every repo chip shows), no AGENTS.md ("Existing project detected") |
| `storefront-wt/` | repo worktree entry | linked worktree of storefront on a detached HEAD |
| `storefront-scan/` | Scan and set up | same project; this one gets AGENTS.md written into it |
| `empty-app/` | purpose question | empty folder ("Set up this new workspace") |
| `field-notes/` | docs offer, symbol empty state | .md/.csv/.txt only ("Set up this workspace", Analyze documents first; no TS for the symbol graph) |
| `bigrepo/` | hub cap | 650 TS modules, more than the 600-hub drawing cap |
| `served/hello-service.git` | Settings clone | Express project, cloned into the engine's `~/.omp/lucid-workspaces` |
| `served/storefront.git` | code graph to IDE | clone lands inside the engine's home, where the editor may read and save (`desktop/editor.ts` safePath) |
| `served/chat-export.git` | chat import, Agent purpose | a ChatGPT `conversations.json` (3 conversations, 8 user messages); a Fleet clone puts it inside the engine's home, where imports are confined (`desktop/personal.ts` importChatExport, confineToHome) |

`gitserve.mjs` serves `served/` as dumb-http git and answers 401 for any path under `/private/`, which gives the
"Clone failed" auth hint. The ssh failure uses `ssh://git@127.0.0.1:1/...`: the connection is refused at once and no
key is offered.

`gen-D.mjs` writes the part manifest: `node docs/parity/captures/areas/WORKSPACE.fixtures/D/gen-D.mjs`.
