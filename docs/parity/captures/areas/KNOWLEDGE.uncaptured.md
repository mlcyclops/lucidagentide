# KNOWLEDGE rows not filmed

Status: capture work stopped by owner order 2026-12-21 before the area was finished. Rows listed in no entry of `KNOWLEDGE.manifest.json` are not yet decided; the reasons below are the ones found so far.

- Import chat history, Import files, vault and CUI archive happy paths (KNOWLEDGE-091 to 093, 116 to 128 success paths): the import folder must sit inside the engine HOME, which the harness wipes and restores, so no export folder can be planted; with DISPLAY set the engine opens a native zenity dialog on the host screen instead of the in-page chooser. Entries only film the chooser and the refusal.
- KNOWLEDGE-020 (system resources blocked), 034-036 timing, 047 cap, 086, 105 to 110: need a loaded or failing host, real sign-in or real packs.
- KNOWLEDGE-042, 043, 136, 155, 156, 161: Windows Hello / Touch ID hardware.
- Drag, pinch, wheel rows (004, 033, 055, 172, 188): the harness has no drag or wheel step.
- Engine-only or background rows (007, 012, 018, 048, 060, 106, 169 to 171, 175, 179 to 182, 184, 185, 195, 199, 200): nothing on screen to film.
