# lucid-relay porting notes

## `collab` (tools/relay/serve.ts over desktop/collab/relay_server.ts)

- `IDLE_TIMEOUT_SEC` is the whole silence allowed, as Bun's `idleTimeout`: a silent socket is pinged 16, 8 or 4 s
  (by the timeout's size) before it and dropped when it elapses. Bun also rounds to its 4 s sweep; this does not.
- An oversized frame is answered with close code 1009; Bun drops the connection (1006).
- A managed bind policy is enforced here (`src/collab_policy.rs`, managed_config.ts `authorizeRelayBind`, same
  refusals and messages). serve.ts does not check it: in TypeScript only the engine's embedded relay does
  (desktop/dev.ts `serveRelay`). On a managed machine without `collab.allowedBinds`, the default `0.0.0.0` is
  therefore refused.
- Not ported: the Windows Group Policy registry. A policy set only there does not restrict this broker.
