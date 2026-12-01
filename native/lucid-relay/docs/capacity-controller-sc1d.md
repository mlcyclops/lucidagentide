# Capacity controller and Azure (SC-1d)

Contract SC-1 revision 6, sections 2.3, 2.4, 3, 6, 7 and 12 (P1, P2, P4, P24, P26). This is the operator's guide for
`src/capacity_policy.rs`, `src/capacity_controller.rs`, `src/capacity_azure.rs`, the attested join in
`src/meet_nodes.rs`, the Capacity page of the Admin Console (Meeting Hub, Capacity) and `deploy/azure/` (its own
README). It builds on the media pools of `docs/media-pools-sc1b.md`.

## 1. The capacity policy (2.4)

Signed by the organization root (or the signer's intermediate) like the org storage and AI maps: wire
`{policy, sig, chain}`, signed bytes `lp("lucid-meet-capacity-policy-v1", CE-1 canonical JSON)`.

```json
{"v": 1, "org": "acme", "issued": 1764547200, "expires": 1796083200,
 "regions": {
   "us-east": {"relay": {"min": 2, "max": 4}, "media": {"min": 2, "max": 12}, "turn": {"min": 1, "max": 4}, "mode": "auto",
               "provider": {"kind": "azure", "subscription": "<subscription id>", "location": "eastus",
                            "scale_sets": {"media": "<scale set resource id>", "turn": "<scale set resource id>"}}},
   "eu-onprem": {"relay": {"min": 2, "max": 3}, "media": {"min": 1, "max": 6}, "turn": {"min": 1, "max": 2}, "mode": "manual"}}}
```

- At most 32 regions; each pool `min` and `max` from 0 to 1000 with `min <= max`; `expires` at most 400 days after
  `issued`. `auto` needs an `azure` provider with a scale set; scale sets name only `media` and `turn` (relays are
  added by an admin, Q2 and P1), each in the policy's subscription.
- The relay maximums summed over regions never exceed the license's `relays`, and `auto` is refused on the `standard`
  edition (6). Both are checked before anything is kept or signed.
- A relay keeps one capacity policy (its pools belong to one deployment): a newer `issued` of the same org replaces it;
  another org's is refused while the held one is in date. An expired policy is shown but not in force (no decisions).
- Ways in: the Capacity page's Upload signed policy (step-up, audited `meet.capacity.policy`), `POST /v1/org/capacity
  {session, signed}` (a relay admin, as `/v1/org/storage`), and `POST /v1/org/capacity/sign {session, policy, proof,
  ts}` (an org admin's device; the relay asks the certificate server `sign_org_capacity`). Kept in state.json
  `ext.pc.capacity` and verified again at every start.

## 2. The controller (3)

Runs on the Admin Console's minute on the node that may write (MR-1 2.4). Inputs: every node of the registry that is
not removed (state, `load`, rooms or allocations, cloud instance) and this relay's own row.

| Rule | Value |
|---|---|
| Scale out (N+1, P24) | pool demand (sum of serving nodes' `load`) above 0.70 x (n - 1) for 5 min, or any node above 0.90 for 1 min; by the fewest nodes that bring demand under 0.70 x (n + k - 1) |
| Scale in | average below 0.30 for 30 min, above `min`, nothing joining or draining, and demand at most 0.70 x (n - 2) after the removal; the node with the fewest rooms (media) or allocations (TURN) |
| Floors and ceilings | below `min`: grow to `min` at once; above `max` (or relays above the license): shrink by one |
| Cooldown | 10 min after any change of a pool |
| Automatic drain | 30 min (2.2), then the node is removed (certificate revoked) and its instance deleted |

- `auto` regions with a scale set for the pool: the adapter sets the scale set's desired count; a scale-in drains the
  node through the SC-1b drain path first, removes it once its rooms are 0 (or its LiveKit stopped, or the drain limit
  passed), then deletes its instance.
- `manual` regions, every relay pool, and `auto` regions on a relay without relay.json `azure`: a recommendation only
  ("eu-onprem media pool at 82 percent for 5 min: add 1 media node"), shown on the Capacity page with Add capacity
  prefilled, and an attention item `capacity-recommend` that the console mails to every admin who has not chosen
  otherwise in Your account, Email me about. A manual region never calls a provider and is never drained by the
  controller.
- A provider that refuses access (Entra refusing the federated token, ARM 401 or 403) stops automatic mode in that
  region: a `capacity-denied` alert (bad, mailed) until an admin presses Resume (step-up, `meet.capacity.resume`).
- Every decision (`capacity.scale-out`, `scale-in`, `remove`, `recommend`, `denied`, `resume`, `failed`) goes to the
  console's audit log (actor `relay`, target `<region>/<role>`) with the signals behind it: average, highest and summed
  load and the node counts. The last 50 show on the Capacity page; the record is `state_dir/capacity-controller.json`.
- The tick runs on its own thread, started by the console's minute (never two at once), with a 2 min budget for
  provider calls on top of each call's 20 s timeout. The Capacity page and Overview read what the last tick published
  (`as_of`), so they never wait on Azure; Resume and a new policy start a tick at once.
- The Lucid Admin Console (fleet) shows the same page under Meeting Hub, Capacity (scope `config`), and takes the
  `capacity-recommend` and `capacity-denied` items a relay pushes, mailed by default there too.

## 3. relay.json `azure` (P4)

```json
"azure": {"tenant": "<tenant id>", "client_id": "<user-assigned identity client id>",
          "token_file": "/var/run/secrets/azure/tokens/azure-identity-token", "attest_ca": "/etc/lucid-meet/azure-imds-ca.pem"}
```

- No secret: the relay exchanges the short-lived OIDC token the organization's issuer writes to `token_file` for an ARM
  token of the identity (workload identity federation, client assertion), caches it until 5 min before it ends, and
  calls only `PATCH <scale set>` (`sku.capacity`), `POST <scale set>/delete` (one instance) and `GET <scale
  set>/virtualMachines?$expand=instanceView` (api-version 2024-07-01). The identity's exact rights and how they are
  assigned per scale set are in `deploy/azure/README.md` section 7.
- `attest_ca` holds the root and the issuing CAs of the IMDS signing certificate (`metadata.azure.com` or a regional
  `<region>.metadata.azure.com`); the attested document carries only the leaf. `deploy/azure/README.md` section 9
  says where to get the production chain and how to check it.
- `media_pools.<region>` takes `"tls": true` beside `address` for a managed Redis that answers TLS only (Azure: port
  6380); the join answer passes it on and the node's LiveKit uses TLS (P26).

## 4. Automatic join (2.3, P2)

1. The node makes its key and asks `POST /v1/nodes/nonce {role, region, spki_sha256}` (nodes port, no client
   certificate): a 10-digit nonce, single use, 5 min, bound to the role, the region and the SHA-256 of the key's
   SubjectPublicKeyInfo.
2. It fetches IMDS `/metadata/attested/document?api-version=2020-09-01&nonce=<nonce>` and posts `POST /v1/nodes/join
   {attestation: {provider: "azure", nonce, document}, role, region, address, csr_pem}`.
3. The relay takes the nonce (the CSR's key must be the bound one), checks the PKCS #7 signature and chain to
   `attest_ca`, the document's nonce and validity, the policy's subscription, then looks the `vmId` up in the policy's
   scale set for the role through ARM: in the policy's location, running and provisioned. Each `vmId` joins once
   (`nodes.json` `instances`); the certificate server is asked with `code_sha256` = SHA-256 of `azure-vm:<vmId>`, so
   its ledger also makes one certificate per instance.
4. From there the node is a node like any other (joining, serving after its first health report); the registry keeps
   its instance's resource id, which the controller deletes after a scale-in.

`meet-linux.sh --role media|turn --region <region> --attest azure --relay <nodes_public> --ca <org CA>` does all of it;
the Azure scale sets of `deploy/azure/` run it from cloud-init.

## 5. Relays (Q2, P1)

The controller only recommends relays ("add 1 relay (an admin adds it with the relay installer and signs the
directory)") and never above the license. MR-1's directory is signed by the root on the issuer's side and uploaded to
the relay; the relay has no step-up flow that signs a directory with a new node, so preparing a relay and the step-up
signature are SC-1e.
