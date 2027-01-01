# Electron before-stills

Taken on frmwrk (Linux) with the parity capture harness in stills mode, Electron build of this branch. Each area ran once, then a judge pass, then one fix round. What a fix round could not get right is listed below and in each area's `*.uncaptured.md`; those stills get taken when the feature is ported.

Verdicts are the first judge pass (one line per still, `ID PASS` or `ID FAIL reason`) in `verdicts/<AREA>.txt`. Fixers retook every FAIL and every entry that failed to capture, and read each new still by eye. The lead opened 5 PASS rows per area for SECURITY, SETTINGS, WORKSPACE and COLLAB; the 3 wrong ones found that way were retaken.

Stills live on the `pr-assets` branch, pinned by commit:

| Area | Entries | Left failing | Stills |
| --- | --- | --- | --- |
| SHELL | 83 | 1: APP-STAGE-CHIP (Esc does not park the stage, app.ts:5632) | [e7a6b20e](https://github.com/mlcyclops/lucidagentide/tree/e7a6b20ee663d17eba57951833b669d7af02b6bd/parity/before/SHELL) |
| PLUGINS | 37 | 0, 2 kept with narrowed captions (SKILL-RESCAN, SKILL-STUDIO-ANALYZE) | [c907abd6](https://github.com/mlcyclops/lucidagentide/tree/c907abd6d5861429365b9cdc4e11251dfb04e960/parity/before/PLUGINS) |
| KNOWLEDGE | 60 | 7: DECRYPTING, LIVE, LOCKED, LOCKED-CAPS, KB-NEW, KB-IMPORT, KB-ROWS | [b8ee291b](https://github.com/mlcyclops/lucidagentide/tree/b8ee291b24c751278756dc69cb63a3491541b1a8/parity/before/KNOWLEDGE) |
| ASK | 94 | 5: ACTION-CARD, ACTION-CONFIRM, ACTION-DISMISS, LOST-CHIPS, REC-TRAIL | [03c800d9](https://github.com/mlcyclops/lucidagentide/tree/03c800d99f413e212b512f9f2c30e372973da3bc/parity/before/ASK) |
| CHAT | 76 | 6: LANE-TABLE, BUDDY-PUSH, SPEAK-DOCK, COMPOSER-SEND, MD-RENDER, NO-RESPONSE | [0fa055db](https://github.com/mlcyclops/lucidagentide/tree/0fa055dbfbefc58748e65f4dafed9867fd1b0469/parity/before/CHAT) |
| FLEET | 215 | 25: HUBMAP-STOP, HUBMAP-RECOVER-LIST, HUBMAP-RECOVER-RUN, SPAWNFORM-RAIL, LANEPREVIEW, HUBMAP-PREVIEW, SPOKE-HUBS, BUDDY-ASK, GOAL-TASK, AGR-ACTIVATE-TAKEOVER, AGR-ADD, JOBSHEET-TILE, RAILAG-ADD, LREVIEW-DIFF, RAILAG-ONCE, LANEX-STAGEMENU, LANEX-PUSH, REVIEW-NOTES, SPAWNX-RECOVER, SPAWNX-PUSH, SPAWNX-RECOVER-ARCHIVE, SPAWNX-AGENT-COPYWT, SPAWNX-HUBS, AGTSCHED-SAVE, SPINUP-SLOW | [29f899fa](https://github.com/mlcyclops/lucidagentide/tree/29f899fad82358d78d09fa70022eaa15e2707d90/parity/before/FLEET) |
| SECURITY | 55 | 0 | [09612b74](https://github.com/mlcyclops/lucidagentide/tree/09612b745cac019afd5685c29b7cafb90e7f9b38/parity/before/SECURITY) |
| SETTINGS | 63 | 2: SOVEREIGNTY, VIZ-GPU; 7 SETTINGS-VAULT* not taken (they write the login keyring) | [e60a5ed2](https://github.com/mlcyclops/lucidagentide/tree/e60a5ed21f22c242a494e601dd51e5621778cf6c/parity/before/SETTINGS) |
| WORKSPACE | 110 | 10: D-FIND-REPOS, D-SETUP-AGENT-PURPOSE, D-IDE-TOOLSTEP, SWITCH-SHEET, SESS-REVIEW-NOTES, A-PREVIEW-KINDS, AGENTS-TOGGLE, SESS-MANY, D-IMPORT-AI, D-SWITCH-PATH | [ee92cdd8](https://github.com/mlcyclops/lucidagentide/tree/ee92cdd88df254a0aabb842338060a92310b645d/parity/before/WORKSPACE) |
| COLLAB | 68 | 4: P2P-GUEST-PROMPT, SHARE-P2P-LIVE, REMOTE-FOLLOWUP, REMOTE-SLOW | [3e5e3d5f](https://github.com/mlcyclops/lucidagentide/tree/3e5e3d5fb937e2f72d5f3f36cf8d49c6bdd01b91/parity/before/COLLAB) |
| CREATOR | 133 | 6: DESIGNA-EXPORT-OPTIONS, DESIGNA-MOTION, DESIGNB-TL-CUBIC, STUDIO-CUI-REFUSED, PANES-CUI-ENDPOINTS, DESIGNA-LAYER-REORDER | [0dad21aa](https://github.com/mlcyclops/lucidagentide/tree/0dad21aa3c113aff00d8eed1d52c1c7ebc93f9da/parity/before/CREATOR) |

WORLDS, VIZ and PLAY are deferred past the merge to master and have no stills here. Windows is tested separately.

Some area folders also hold older takes from the first wave; when a newer still of the same id exists it replaced the old one.

## Harness defects the fixers worked around

- `parity_capture/env.mjs` child env allow list drops `BUN_OPTIONS` and `QA_AGENT_MODEL`, so per-run preloads and model overrides never reach the engine.
- Setup runs with the virtual clock frozen: setup toasts never expire and timer-driven UI does not update during setup.
- The selector fallback passes `wait_for visible` on a hidden element.
- The first entry of a run is not restored from the engine snapshot.
- No right-click step; drag cannot reorder HTML5 draggable rows.
