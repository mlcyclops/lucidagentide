# Media pools (SC-1b): sizing and running a region's media and TURN nodes

Contract SC-1 revision 6, sections 2.1 to 2.5, 3.1, 3.4, 8 and 12 (P3, P25 to P28). This is the operator's guide for
the relay code in `src/meet_nodes.rs` and `src/meet_sfu.rs` and the installer roles in `deploy/meet-linux.sh`.

## 1. What a region's media pool is

- **Media nodes**: LiveKit servers of one region joined into one LiveKit cluster through the region's Redis. Any node
  takes a client's signaling and routes it to the node that hosts the room. A room (one call) always lives on one
  node, so the largest call is bounded by one node (`sfu_max`, at most 1000).
- **TURN nodes**: coturn servers holding the relay's REST secret (`turn_secret_file`), so the credentials the relay
  hands out work on every one of them.
- **Placement (P25)**: the relay picks the region (its own `region` first, then another region with a usable media
  node) and hands out the address of that region's least loaded usable media node. LiveKit's own node selector then
  places the room: `kind: sysload`, `sysload_limit: 0.9`, `sort_by: rooms`, so a new room goes to the node with the
  fewest rooms among the nodes under 90 percent system load. A node that received its first stop signal (draining) is
  never chosen by LiveKit and never handed out by the relay.
- **Trust (P3)**: a node serves only after it joined with a one-time code, received a node certificate from the
  organization's certificate server (SAN URIs `urn:lucid-meet:node:<id>`, `urn:lucid-meet:node-role:<role>`,
  `urn:lucid-meet:region:<region>`) and sent its first health report over mutual TLS with that certificate. The
  relay hands out only serving nodes whose certificate is in date and not revoked and whose agent reported within
  60 s. Grants for a joined node carry `node: {id, region, cert}` (the node certificate and its chain).
- **Single-URL relays** keep working: `sfu_url` (and `turn_host`) are this relay's region's one-node pool. A relay
  with only `sfu_url` behaves as before, and no call is ever moved in a region without a draining node.

## 2. Sizing a region (P28: by rooms, plus one spare)

A room cannot be split, so the node count comes from packing rooms, not from dividing total participants by a
node's capacity.

1. **Node capacity `C`**: the participants one media node carries at 70 percent CPU for the call mix you run (video
   on, simulcast, end-to-end encryption). Until SC-1 publishes a measured value, measure it with
   `tools/relay_load.py` and `client_audio_load.py` against one node; the relay's `load` for a media node uses 1000
   participants and its CPU (`MEDIA_PARTICIPANTS` in `meet_nodes.rs`).
2. **Expected peak rooms**: list the calls that run at the same time at the busiest hour, each with its expected size
   (scheduled meetings from the calendar, large-call history from `GET /api/orgs/{org}/v1/capacity` and the call
   logs). Every room larger than `C` is a sizing error: raise the node size or lower `sfu_max`.
3. **Pack, largest first** (first-fit decreasing): take the rooms from the largest down and put each on the first
   node that still has room for it (sum of sizes on the node at most `C`); open a new node when none has.
4. **Add one spare node**: nodes = packed nodes + 1. The spare absorbs a node loss or a drain without moving calls
   onto a full node (and covers LiveKit's own placement, which balances by room count, not by room size).

Example, `C` = 300: peak rooms 250, 180, 120, 90, 60, 40, 30 x 4. First-fit decreasing: node 1 = 250 + 40
(290), node 2 = 180 + 120 (300), node 3 = 90 + 60 + 30 x 4 (270). Three packed nodes plus one spare: **4 media
nodes**. Dividing the 860 participants by 300 would give 3 and leave no spare.

TURN nodes are sized by relayed bandwidth, not rooms: peak relayed Mbit/s divided by what one node carries (the
relay's `load` uses 1000 Mbit/s), rounded up, plus one spare.

Placement note (measured on VM 250, 2026-12-01): LiveKit reads each node's room count from its stats in Redis, which
it refreshes every few seconds. Rooms created within the same second can land on the same node (two rooms created
1 s apart both went to node A); spaced rooms alternate by room count. This is one more reason for the spare node.

## 3. Running a pool

### 3.1 Redis (P26)

Cloud: a managed Redis of the region. On premises: three hosts with Redis and Sentinel.

```
meet-linux.sh --role redis --region us-east --external-ip 10.0.0.5 --password-file redis.pw
meet-linux.sh --role redis --region us-east --external-ip 10.0.0.6 --replica-of 10.0.0.5 --password-file redis.pw
meet-linux.sh --role redis --region us-east --external-ip 10.0.0.7 --replica-of 10.0.0.5 --password-file redis.pw
```

`redis.pw` is the same file on every host (16 or more letters, digits or `._+=/-`). Open TCP 6379 and 26379 to the
region's media nodes and the other Redis hosts only.

### 3.2 The relay (relay.json)

```json
"region": "us-east",
"sfu_api_key": "<LiveKit API key>",
"sfu_secret_file": "/etc/lucid-meet/sfu.secret",
"media_pools": {
  "us-east": {"sentinel_master": "lucid-us-east",
              "sentinel_addresses": ["10.0.0.5:26379", "10.0.0.6:26379", "10.0.0.7:26379"],
              "password_file": "/etc/lucid-meet/redis-us-east.pw"},
  "eu-west": {"address": "redis.eu-west.internal:6379", "password_file": "/etc/lucid-meet/redis-eu-west.pw"}
},
"drain_max_s": 14400,
"nodes_port": 8445,
"nodes_public": "https://relay.example.org:8445",
"signer_url": "https://signer.example.org:8443"
```

- `media_pools` names each region's Redis (an `address`, or a Sentinel master with its addresses) and the file with
  its password. A media node's join answer carries it with the LiveKit API key and secret, so every node of the
  cluster checks the tokens the relay mints.
- `nodes_port` is a TLS listener with the relay's own certificate where a client certificate is optional: the join
  needs none, health reports and renewals need the node certificate, and a relay admin's device certificate lists,
  drains and removes nodes (`GET /v1/nodes`, `POST /v1/nodes/{id}/drain`, `DELETE /v1/nodes/{id}`). Open it to the
  nodes only.
- `drain_max_s` (60 to 86400, default 4 h for manual regions): how long a draining media node keeps its calls.
- Node certificates come from the certificate server (`signer_url`): without it no join code can be made.
- The government profile needs `sfu_ca` for media pools as for `sfu_url`.

### 3.3 Adding a node (manual mode)

1. Admin Console, Meeting Hub, Add capacity (`POST meet/nodes/code {role, region, reason}`, step-up): a join code
   `lj1-...`, valid 24 hours, single use, bound to its role and region, shown once; the answer's `file` is the join
   file for an air-gapped site (relay address, role, region, code, expiry, organization CA).
2. On the node:

```
meet-linux.sh --role media --region us-east --host media3.example.org --external-ip 198.51.100.9 \
  --tls-cert media3.crt --tls-key media3.key --join lucid-join.json
meet-linux.sh --role turn --region us-east --host turn2.example.org \
  --tls-cert turn2.crt --tls-key turn2.key --join lj1-<code> --relay https://relay.example.org:8445 --ca ca.crt
```

   The TLS pair is a publicly trusted certificate for the node's name (apps reach LiveKit and `turns:` with their
   system roots, or `sfu_ca` under the government profile). Open, for media: TCP 7443 (`--sfu-port`), TCP 7881,
   UDP 50000 to 60000; for TURN: UDP and TCP 3478, TCP 5349, UDP 49160 to 49260. Keep TCP 6789 (LiveKit metrics)
   closed.
3. The node is `joining` until its agent's first health report (every 15 s), then `serving`.

### 3.4 Draining and removing a node

1. Admin Console: drain the node (`POST meet/nodes/drain {node, reason}`, step-up). The relay stops handing it out
   at once; a draining TURN node leaves every `/v1/ice` answer.
2. A media node's agent hears `drain` and sends LiveKit its first stop signal: LiveKit marks itself shutting down,
   its selector gives it no new room, and its running calls continue.
3. Calls end on their own, or after `drain_max_s` the agent hears `stop` and sends the second signal: LiveKit closes
   its rooms, and the relay's next media sync (at once when the agent reports LiveKit stopped) drops every seat of
   each call whose room closed; the apps rejoin the room (MR-1 contract 3.1) and the new call lands on a serving
   node.
4. Remove the node (`POST meet/nodes/remove {node, reason}`, step-up): only a draining or never-served node; the
   certificate server revokes its certificate (`revoke_node`) and the relay refuses its serial from then on. Then
   `meet-linux.sh --role media uninstall` on the host.

### 3.5 Docker hosts, lost nodes and shared clusters

- `meet-docker.sh` takes the same roles and options. Each service runs in a container of a pinned image on the
  host's network (LiveKit `livekit/livekit-server:v1.13.11`, Caddy 2.10.2, coturn 4.7.0, Redis 8.0.2, each by
  digest) under `/opt/lucid-relay-docker/node/<role>`, and the same node agent runs on the host (systemd timer); it
  signals the container (`docker kill --signal=SIGTERM`) where the Linux install signals the unit. The host needs
  jq, openssl and curl.
- A serving media node whose agent goes silent for 60 s (a crashed host) is no longer handed out, and its region's
  media sync moves every call whose room its cluster closed or cannot answer for (ListParticipants fails), as a
  drain does.
- Each relay keeps a 6-hex tag in `nodes.json`; the LiveKit rooms it names (stay rooms `<room>.s<tag><6 hex>`,
  dial-in and outbound phone rooms) carry it, and its sync deletes only unknown rooms with its own tag, so relays
  sharing a region's cluster (MR-2) never delete each other's rooms.

### 3.6 Signals (3.1)

`GET /api/orgs/{org}/v1/capacity` lists, per relay, `nodes`: the relay itself (`conn_open`, `signin_rate` per
minute, `req_p95_ms`, `cpu_pct`, `load`) and each media node (`rooms`, `participants`, `egress_mbps`, `cpu_pct`,
`load`) and TURN node (`allocations`, `relay_mbps`, `cpu_pct`, `load`), with `state` (`joining`, `serving`,
`draining`). `load` is 0 to 1: a relay's highest of CPU, people against 2000 (measured 2026-11-30) and p95 against
1 s; a media node's highest of CPU and participants against 1000; a TURN node's highest of CPU and relayed Mbit/s
against 1000. The same rows reach the Admin Console with each metrics snapshot (fleet event `capacity`).

## 4. The certificate server's operations

The relay asks the organization's certificate server (`relay/meet_signer.py` in the MeetingHubaddon repository) over
its existing mutual TLS client (the relay's certificate-server client certificate authorizes the call; the signer
keeps each join code's SHA-256 in its ledger, so a code makes one certificate):

- `sign_node {csr_pem, node, role, region, code_sha256, renew_of}`: a client-auth certificate for the CSR's key with
  the three SAN URIs above, issued by the organization CA; `renew_of` names the serial a renewal replaces (null for a
  join). Answer `{state: "signed", cert_pem, chain_pem}`. The relay checks the key, the URIs and the chain to
  `client_ca` before it keeps anything.
- `revoke_node {node, serial}`: the serial on the organization CRL. Answer `{ok: true}` (with `crl_pem` when it has a
  new list).
