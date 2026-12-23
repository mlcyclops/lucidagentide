# lucid-relay porting notes

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/collab/relay_server.ts` | `f08e3e7bae26a73b560f6916a1347b32a1e2123a` | `5e7bba2469` |
| `desktop/managed_config.ts` | `3e98a3412a004fa0be8e363a017eafd86246c579` | `c888815402` |

## `collab` (tools/relay/serve.ts over desktop/collab/relay_server.ts)

- `IDLE_TIMEOUT_SEC` is the whole silence allowed, as Bun's `idleTimeout`: a silent socket is pinged 16, 8 or 4 s
  (by the timeout's size) before it and dropped when it elapses. Bun also rounds to its 4 s sweep; this does not.
- An oversized frame is answered with close code 1009; Bun drops the connection (1006).
- A managed bind policy is enforced here (`src/collab_policy.rs`, managed_config.ts `authorizeRelayBind`, same
  refusals and messages). serve.ts does not check it: in TypeScript only the engine's embedded relay does
  (desktop/dev.ts `serveRelay`). On a managed machine without `collab.allowedBinds`, the default `0.0.0.0` is
  therefore refused.
- Not ported: the Windows Group Policy registry. A policy set only there does not restrict this broker.
