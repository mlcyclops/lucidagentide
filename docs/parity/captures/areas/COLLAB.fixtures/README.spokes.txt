remote-spokes fixture for parity captures
=========================================

What it does
  install.mjs puts a fake "remote-spokes" hub plugin (daemon kind, unsigned, source private) into a QA engine data
  root, with a running-intent file, so the engine starts it at launch (desktop/dev.ts plugins.autostart). The Remote
  agents rail button (#railRemote) and view (aside#remoteSpokes) then appear. hub.mjs answers the /host/* routes
  desktop/remote_spokes.ts calls. Nothing in the repo is edited.

Files
  hub.mjs      the fake hub (copied into the plugin dir; its sha256 goes into lucid-plugin.json "files")
  install.mjs  bun install.mjs <engineDataRoot>   (validates with the repo's validatePluginManifest + readInstalled)
  watch.sh     TMPDIR=<run's TMPDIR> watch.sh <port> [timeout-s]   waits for a fresh <TMPDIR>/lucid-qa-fleet-<port>/data
  mode         one word, read on every request (default normal when missing or unknown)

Launch order (one capture run on engine port P)
  1. echo normal > mode                       (or the mode the first screens need)
  2. TMPDIR=<same TMPDIR the run uses> ./watch.sh P &      (start BEFORE the run; it ignores a leftover data dir)
  3. start the parity capture run (cli.mjs) on port P with that TMPDIR.
  Why this works: start_qa_fleet.mjs wipes <TMPDIR>/lucid-qa-fleet-P, creates data/, then boots the engine. watch.sh
  installs within ~0.2 s of data/ appearing. If the first engine boot already autostarts the plugin, fine; if it raced
  past it, the harness's snapshot() (cli.mjs:139, called from electron_backend.mjs:300 after the priming launches)
  stops the engine, copies the folder WITH the plugin and restarts it with --keep, and every restore() (cli.mjs:140)
  restarts from that copy, so every captured entry boots with the plugin and autostarts it.
  Do NOT install after the snapshot: restore() copies the snapshot back over the folder and the plugin is gone.
  The hub exits by itself when its engine dies (ppid check every 2 s), so harness restarts leave no orphan.
  hub.mjs runs via "#!/usr/bin/env bun": bun must be on the engine's PATH (cli.mjs puts it there).

Modes (write the word into ./mode; takes effect on the next request, no restart)
  normal    hub "workstation", scopes recall+drive+approve, presence none, 8 agents:
              vm-218        busy: working task triage-flaky-tests (251-entry journal: recall shows 200, notice
                            "51 older journal entries are not shown"); idle task migrate-auth-sessions marked
                            interrupted (Resume button) + turn-interrupted alert; lane policy memory
              azure-eastus  approval: task release-prep awaiting_approval, one parked action (Approve/Deny,
                            digest matches askDigest), engine-restarted alert; plus error, stopped and closed tasks;
                            its journal has every session event kind (COLLAB-296) incl. one suspicious turn
                            (private-use char) and one withheld turn (zero-width char)
              vm-217        idle: one closed task with review branch, local Ollama models, GPU host, EMPTY journal
              dgx-spark     busy from its box: workloads 1 running (LoRA fine-tune) + 2 staged, serve paused, gate paused
              lab-laptop    offline (reachable false, error text)
              edge-01       silent since 7 min: crashed + cert-expiring alerts
              pi-kiosk      checking (never answered yet)
              old-build-box deactivated ("unplugged for the hardware refresh")
  idle      same agents, nobody working or waiting: no approvals, no Resume, DGX has only a staged job
  empty     hub set up, zero agents ("This hub has no remote agents yet." + Add an agent button)
  notsetup  /host/spokes answers {hub:null}: "This hub is not set up yet. Finish setup in the Remote Agents panel."
            + "Set up in the admin panel" button
  badreply  /host/spokes answers a JSON array: "The Remote Agents plugin sent an answer the IDE cannot read."
  slow      the first /host/spokes after the mode file was last written waits 6 s ("Asking the hub..." state);
            later ones answer at once. Re-write the file (echo slow > mode) to arm it again. The view's first ask
            happens at page load (initRemoteView), so arm it right before the launch/reload you film.

Planned screens -> mode
  rail button + badge, view Agents list, detail pane, Resume, Approve/Deny, session/journal, recall, Start a task,
  Admin tab, DGX workloads, alerts, offline/silent/checking/deactivated rows     normal
  nobody working list ("No remote agent holds a task" foot note)                idle
  no agents yet                                                                 empty
  not set up                                                                    notsetup
  unreadable answer                                                             badreply
  loading ("Asking the hub...")                                                 slow
  Note: the renderer keeps its last snapshot; after a mode change press Refresh ([data-rsv-refresh]) or wait for the
  poll (5 s while the view is open, 30 s while closed).
