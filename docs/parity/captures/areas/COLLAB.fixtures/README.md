# COLLAB fixtures

Two stand-ins let the QA engine show screens that need a Lucid Meeting Hub or the Remote Agents plugin. Every entry that
depends on one says "(with the fixture hub)" in its title and caption, so a still is never mistaken for a real hub. They
hold canned text only: no real endpoint, key or account.

| File | What |
| --- | --- |
| `meetings_stub.ts` | Meeting Hub `/ext` API on 127.0.0.1:8129 (`STUB_HUB_PORT` moves it). Pair code `123456`. Mode word read per request from `meeting-mode`: `normal`, `empty`, `todofail`, `markfail`, `slowdetail`. Searches `xerror`, `xlocked`, `xnomatch`, `xmany` give the error, locked, no-match and pager states. |
| `hub.mjs`, `install.mjs` | Fake `remote-spokes` plugin (daemon kind, unsigned, private). `install.mjs <engineDataRoot>` writes it plus a run-intent file so the engine autostarts it and shows the Remote agents rail. Mode word read per request from `spokes-mode`: `normal`, `empty`, `idle`, `notsetup`, `badreply`, `slow`, `recallfail`. Details of each agent in `README.spokes.txt`. |
| `watch.sh` | Installs the fixtures into the run's QA folders once they exist. |

## Why the Meeting Hub port is 8129 here

The engine reads the Hub address in `desktop/meetings_hub.ts:100-112`: `LUCID_MEETING_HUB_URL` first (the QA engine strips
every `LUCID_*` variable, `desktop/scripts/fleet_demo/start_qa_fleet.mjs:106`), then `~/.lucid-meetings/hub-endpoint.json`
in the QA home, then the default port 5123. `watch.sh` writes that endpoint file (port 8129, fixture key) into the QA home,
and the stub answers the `/ext/hello` key proof, so the default port is not used.

## Run

1. Choose the modes: `echo normal > meeting-mode`, `echo normal > spokes-mode` (in this folder).
2. Meetings screens: `bun meetings_stub.ts &`, then start the watcher before the capture:
   `TMPDIR=<the run's TMPDIR> MEETINGS_PORT=8129 NO_SPOKES=1 ./watch.sh <engine port> &`.
   The two "no Hub" entries (`COLLAB-MEETINGS`, `COLLAB-MEETINGS-SEARCH`) run without the stub and without the endpoint file.
3. Remote agents screens: `TMPDIR=<the run's TMPDIR> ./watch.sh <engine port> &` (installs the plugin), then capture.
   The watcher has to start before the capture, because the harness copies the QA folder at its first snapshot.
4. Capture with `--only`, for example `node desktop/scripts/parity_capture/cli.mjs capture --side before --backend electron --manifest docs/parity/captures/areas/COLLAB.manifest.json --out <dir> --port <8120-8129> --only COLLAB-REMOTE-LIST`.
5. Mode entries: write the mode word, then run only that entry. `meeting-mode`: `empty` MEETINGS-EMPTY, `todofail` MEETINGS-TODOS-UNREADABLE, `markfail` MEETINGS-TODO-ERROR, `slowdetail` MEETINGS-DETAIL-LOADING. `spokes-mode`: `empty` REMOTE-EMPTY, `idle` REMOTE-IDLE, `notsetup` REMOTE-NOTSETUP, `badreply` REMOTE-BADREPLY, `slow` REMOTE-SLOW (arm by rewriting the file), `recallfail` REMOTE-SESSION-ERROR; everything else uses `normal`.

Not verified until a run: that the engine autostarts the plugin and the rail shows, that the plugin directory's extra
`mode-path` file passes the file-hash check, and that the endpoint file reaches the engine. Start the stub on 8129 and
the engine on a port of the area's range (8120 to 8129); the relay port 8128 used by the share entries must stay free
of both.
