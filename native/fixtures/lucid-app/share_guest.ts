// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// A guest with an edit link, for `real_engine_hosts_a_share_a_guest_joins` (lucid-app/src/boot.rs):
// joins the share the Rust window hosts, drives it, leaves, and comes back for what it missed. The
// link comes in LUCID_SHARE_LINK and is never printed.

import { importRoomKey } from "../../../desktop/collab/crypto.ts";
import { CollabGuest, type GuestCallbacks } from "../../../desktop/collab/guest.ts";
import { parseShareLink } from "../../../desktop/collab/link.ts";
import { CollabSocket } from "../../../desktop/collab/relay_client.ts";

const link = parseShareLink(process.env.LUCID_SHARE_LINK ?? "");
const key = await importRoomKey(link.key);

function guest(callbacks: GuestCallbacks, since = 0): CollabGuest {
  const wsUrl = `${(link.relay ?? "").replace(/\/+$/, "")}/r/${link.roomId}`;
  const socket = new CollabSocket({ wsUrl, role: "guest", key });
  const g = new CollabGuest(socket, { name: "Priya", writeToken: link.writeToken }, callbacks);
  g.seedSince(since);
  g.start();
  return g;
}

function fail(what: string): never {
  console.log(`guest: ${what}`);
  process.exit(1);
}

async function until(what: string, done: () => boolean): Promise<void> {
  const end = Date.now() + 30_000;
  while (!done()) {
    if (Date.now() > end) fail(`timed out waiting for ${what}`);
    await Bun.sleep(25);
  }
  console.log(`guest: ${what}`);
}

const PROMPT = "first prompt of a guest";
let readOnly: boolean | null = null;
let offered = false;
let events = 0;
const turns: { text: string; from: string; seq?: number }[] = [];
const first = guest({
  onWelcome: (w) => { readOnly = w.readOnly; },
  onOptions: () => { offered = true; },
  onUserTurn: (text, from, seq) => { turns.push({ text, from, seq }); },
  onEvent: () => { events++; },
});
await until("welcomed as an edit guest", () => readOnly === false);
await until("offered the host's models and folders", () => offered);
if (first.setModel("no/such-model") || first.setWorkspace("no-such-folder")) fail("a pick that was never offered was sent");

first.sendPrompt(PROMPT);
await until("the host ran the prompt under the guest's name", () => turns.some((t) => t.text === PROMPT && t.from === "Priya"));
await until("the turn came back as it ran", () => events > 0);

const seen = Math.max(...turns.map((t) => t.seq ?? 0));
first.leave();
let missed: string[] | null = null;
const again = guest({ onWelcome: (w) => { missed = w.transcript.map((t) => t.text); } }, seen);
await until("welcomed again", () => missed !== null);
if ((missed ?? []).includes(PROMPT)) fail("the replay repeated a turn the guest had");
again.leave();

let whole: string[] | null = null;
const late = guest({ onWelcome: (w) => { whole = w.transcript.map((t) => t.text); } });
await until("welcomed late", () => whole !== null);
if (!(whole ?? []).includes(PROMPT)) fail("a late guest did not get the session so far");
late.leave();
console.log("guest: all checks passed");
process.exit(0);
