// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes tests/fixtures/differential.json from the original TS. Run from the repo root:
//   bun native/crates/lucid-relay-client/diff/gen.ts
import { cases as browser_keys } from "./browser_keys.ts";
import { cases as cli_forwarder } from "./cli_forwarder.ts";
import { cases as device_stt_policy } from "./device_stt_policy.ts";
import { cases as drive_file } from "./drive_file.ts";
import { cases as drive_relay_codes } from "./drive_relay_codes.ts";
import { cases as fleet_status } from "./fleet_status.ts";
import { cases as link } from "./link.ts";
import { cases as net_addrs } from "./net_addrs.ts";
import { cases as preview_snapshot } from "./preview_snapshot.ts";
import { cases as qr } from "./qr.ts";
import { cases as relay_auth } from "./relay_auth.ts";
import { cases as relay_presence } from "./relay_presence.ts";
import { cases as relay_token_cache } from "./relay_token_cache.ts";
import { cases as share_awareness } from "./share_awareness.ts";
import { cases as signaling } from "./signaling.ts";
import { cases as store } from "./store.ts";
import { cases as headed_browser_reveal } from "./headed_browser_reveal.ts";
import { cases as linediff } from "./linediff.ts";
import { cases as answer_chips } from "./answer_chips.ts";
import { cases as tool_describe } from "./tool_describe.ts";
import { cases as lane_transcript } from "./lane_transcript.ts";
import { cases as netdiag } from "./netdiag.ts";
import { cases as sync_state } from "./sync_state.ts";
import { cases as turn_journal } from "./turn_journal.ts";
import { cases as pwa_history } from "./pwa_history.ts";
import { cases as remote_entitlement } from "./remote_entitlement.ts";
import { cases as fanout_host } from "./fanout_host.ts";
import { cases as crypto } from "./crypto.ts";
import { cases as guest } from "./guest.ts";
import { cases as host } from "./host.ts";
import { cases as prefer_p2p } from "./prefer_p2p.ts";
import { cases as relay_client } from "./relay_client.ts";
import { cases as relay_policy } from "./relay_policy.ts";
const modules = {
  browser_keys,
  cli_forwarder,
  device_stt_policy,
  drive_file,
  drive_relay_codes,
  fleet_status,
  link,
  net_addrs,
  preview_snapshot,
  qr,
  relay_auth,
  relay_presence,
  relay_token_cache,
  share_awareness,
  signaling,
  store,
  headed_browser_reveal,
  linediff,
  answer_chips,
  tool_describe,
  lane_transcript,
  netdiag,
  sync_state,
  turn_journal,
  pwa_history,
  remote_entitlement,
  fanout_host,
  crypto,
  guest,
  host,
  prefer_p2p,
  relay_client,
  relay_policy,
};
const out: Record<string, unknown[]> = {};
for (const [name, fn] of Object.entries(modules)) out[name] = await fn();
const dest = new URL("../tests/fixtures/differential.json", import.meta.url).pathname;
await Bun.write(dest, JSON.stringify(out, null, 2) + "\n");
