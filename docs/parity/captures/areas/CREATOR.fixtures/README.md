# CREATOR capture fixtures

Creator Studio, Design and the Creator panes exist only in the Creator build flavor. The capture harness strips
`LUCID_*` from the QA engine's environment, so the flavor is switched on with a Bun preload. Every CREATOR entry
runs on the Creator flavor; its title says so.

Run from the repository root (`$OUT` and `$PORT` are yours):

```sh
# most entries
BUN_OPTIONS="--preload $PWD/docs/parity/captures/areas/CREATOR.fixtures/creator_preload.ts" \
  node desktop/scripts/parity_capture/cli.mjs capture --side before --backend electron \
  --manifest docs/parity/captures/areas/CREATOR.manifest.json --out "$OUT" --port "$PORT" --only ID,ID

# CREATOR-PANES-* except the four endpoint entries: Creator flavor plus blocked model downloads
BUN_OPTIONS="--preload $PWD/docs/parity/captures/areas/CREATOR.fixtures/offline_preload.ts" ...same flags...

# CREATOR-PANES-VIDEO-ENDPOINT, -CAD-ENDPOINT, -CAD-APPROVAL, -CAD-RUNFAIL: also writes two dead-port DGX endpoints
BUN_OPTIONS="--preload $PWD/docs/parity/captures/areas/CREATOR.fixtures/endpoint_preload.ts" ...same flags...

# CREATOR-DESIGNA-AGENT-OPS: stands in for the agent's design tool calls
BUN_OPTIONS="--preload $PWD/docs/parity/captures/areas/CREATOR.fixtures/agent_ops_preload.ts" ...same flags...
```

`quick_fox.wav` is the short WAV that the STUDIO and PANES entries type into the library path field. The
entries name it by an absolute path of the capture host's checkout; copy this file there or edit the path.
