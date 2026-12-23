# Network policy cases

Shared cases for the egress decision. Each file is data, so another implementation can read the same file and must
reach the same decisions.

- `network.json` (ADR-0843): targets, host lists, store files and the decision; `quiet` lists 60 everyday targets
  that never ask. Read by `desktop/network_cases.test.ts`.
- `resolved.json` (ADR-0857): a target, the addresses its name resolves to, the lists (`whitelist`, `egress`,
  `managed`) and the decision (`verdict`). An empty `addresses` list means no lookup was made (an address typed as
  is). `question` is the sentence shown when the name is at an address on the local network. `public_addresses`
  are addresses a resolver gives for the quiet targets, which still do not ask. Read by
  `desktop/resolved_cases.test.ts`.
