# WORKSPACE part E fixtures

`gen-part-E.mjs` writes `WORKSPACE.part-E.manifest.json`. Edit the generator, not the JSON: the MANY and LONG entries are loops of 466 and 1021 steps.

```sh
node docs/parity/captures/areas/WORKSPACE.fixtures/gen-part-E.mjs > docs/parity/captures/areas/WORKSPACE.part-E.manifest.json
node desktop/scripts/parity_capture/cli.mjs validate --manifest docs/parity/captures/areas/WORKSPACE.part-E.manifest.json
/tmp/ws_run.sh /home/alex/laparity-captures/WORKSPACE/stills-E "$PWD/docs/parity/captures/areas/WORKSPACE.part-E.manifest.json" --only WORKSPACE-SIDEBAR
```

No files are seeded. Every session, lane and archive state is made inside the entry through the UI, against the QA engine's scripted fake agent:

- Quick turns (about one second, no approval ask) use prompts that hit the say-only scripts: "Draft the commit message for these staged changes ..." (15_commit_draft.json) and "Explain like you are talking to a 5th grader ..." (10_agent_talk.json).
- A prompt that matches no keyword runs 08_release_notes.json (it has `"default": true`; pickScript, harness/mcp/testing/fake_acp_script.ts:99-110), which thinks, runs tools and stops on one exec approval ask ("Allow once (this command)" / "Block", desktop/acp_backend.ts:122-128). The entries use it on purpose for restored thinking and steps, the failed row, and a busy Main.
- An ingest session is a Main prompt that starts with the extractor sentinel (EXTRACT_SYSTEM, harness/personal/distiller.ts:85; isIngestPrompt, desktop/sessions.ts:138) and also carries a commit-draft keyword so it finishes fast.
- Agent sessions come from a Fleet lane spawned in the entry (Fleet dock > Agent > Spawn), the same steps the FLEET manifest uses.

Never run: captures were stopped by lead order before the first run. Every entry is unverified on screen.
