// Differential cases for link: imports the original TS and records inputs plus outputs.
import {
  formatBrowserLink,
  formatPwaLink,
  formatRelayLink,
  formatShareLink,
  generateRoomId,
  mintRoomLinks,
  parseShareLink,
} from "../../../../desktop/collab/link.ts";
import type { ParsedShareLink } from "../../../../desktop/collab/link.ts";

const bytes = (n: number, seed: number): number[] => Array.from({ length: n }, (_, i) => (i * 37 + seed * 11 + 3) & 0xff);
const u8 = (a: number[] | null | undefined): Uint8Array | null | undefined => (a == null ? a : new Uint8Array(a));

// atob's DOMException text is runtime specific (API.md): record the message only for our own Error throws.
function run(fn: () => unknown): unknown {
  try {
    return fn();
  } catch (e) {
    const err = e as Error;
    if (typeof DOMException !== "undefined" && e instanceof DOMException) return { error: true };
    return { error: true, message: err.message };
  }
}

const parsedJson = (p: ParsedShareLink) => ({
  roomId: p.roomId,
  key: [...p.key],
  writeToken: p.writeToken ? [...p.writeToken] : null,
  relay: p.relay,
});

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const K = bytes(32, 1);
  const T = bytes(16, 2);
  const zero32 = new Array(32).fill(0);
  const ff32 = new Array(32).fill(255);

  // generateRoomId: random, checked by shape only.
  for (let i = 0; i < 10; i++) {
    const id = generateRoomId();
    out.push({ fn: "generateRoomId", input: null, output: { length: id.length, pattern: "^[A-Za-z0-9_-]{22}$", ok: /^[A-Za-z0-9_-]{22}$/.test(id) } });
  }

  const shareInputs: [string, number[], number[] | null][] = [
    ["room", K, null],
    ["room", K, T],
    ["", K, null],
    ["ключ-комнаты", K, T],
    ["a/b\\c", zero32, null],
    ["x.y", ff32, T],
    ["room", bytes(31, 3), null],
    ["room", bytes(33, 3), null],
    ["room", [], null],
    ["room", K, []],
    ["room", K, bytes(15, 4)],
    ["room", K, bytes(17, 4)],
    ["room", ff32, new Array(16).fill(255)],
  ];
  for (const [roomId, key, wt] of shareInputs) {
    out.push({ fn: "formatShareLink", input: { roomId, key, writeToken: wt }, output: run(() => formatShareLink(roomId, u8(key)!, u8(wt))) });
  }

  const browserInputs: [string, string][] = [
    ["https://relay.example.com", "room.abc"],
    ["https://relay.example.com/", "room.abc"],
    ["https://relay.example.com///", "room.abc"],
    ["", "room.abc"],
    ["/", ""],
    ["http://127.0.0.1:8790", "r.s"],
    ["https://héllo.example/путь/", "ключ.x"],
    ["https://a/b/ ", "x"],
    ["C:\\relay\\", "x.y"],
    ["https://r", "#already"],
  ];
  for (const [base, bare] of browserInputs) out.push({ fn: "formatBrowserLink", input: { base, bare }, output: run(() => formatBrowserLink(base, bare)) });

  const baseInputs: [string, string, number[], number[] | null][] = [
    ["wss://relay.corp.internal:8790", "room", K, null],
    ["wss://relay.corp.internal:8790/", "room", K, T],
    ["wss://r//", "room", K, T],
    ["", "room", K, null],
    ["wss://юникод/", "ключ", ff32, T],
    ["wss://r", "room", bytes(31, 5), null],
    ["wss://r", "room", K, bytes(5, 5)],
    ["wss://r", "", zero32, null],
    ["wss://r\\", "a/b", K, null],
    ["https://lucid-agent.web.app/remote/", "room", K, T],
  ];
  for (const [base, roomId, key, wt] of baseInputs) {
    out.push({ fn: "formatRelayLink", input: { base, roomId, key, writeToken: wt }, output: run(() => formatRelayLink(base, roomId, u8(key)!, u8(wt))) });
    out.push({ fn: "formatPwaLink", input: { base, roomId, key, writeToken: wt }, output: run(() => formatPwaLink(base, roomId, u8(key)!, u8(wt))) });
  }

  const relays: { wsBase: string; httpBase: string; pwaBase?: string }[] = [
    { wsBase: "wss://relay.run.app", httpBase: "https://relay.run.app", pwaBase: "https://lucid-agent.web.app/remote" },
    { wsBase: "wss://r/", httpBase: "https://r/", pwaBase: "https://p/remote/" },
    { wsBase: "wss://relay.local", httpBase: "https://relay.local" },
    { wsBase: "wss://relay.local", httpBase: "https://relay.local", pwaBase: "" },
    { wsBase: "", httpBase: "", pwaBase: "" },
    { wsBase: "wss://ю", httpBase: "https://ю//", pwaBase: "https://ю/p//" },
  ];
  for (const relay of relays) {
    for (const allowEdit of [true, false]) {
      for (const [roomId, key, wt] of [["room", K, T], ["ключ", ff32, T]] as [string, number[], number[]][]) {
        out.push({ fn: "mintRoomLinks", input: { relay: { wsBase: relay.wsBase, httpBase: relay.httpBase, pwaBase: relay.pwaBase ?? null }, roomId, key, writeToken: wt, allowEdit }, output: run(() => mintRoomLinks(relay, roomId, u8(key)!, u8(wt)!, allowEdit)) });
      }
    }
  }
  // error paths: wrong key or token length
  for (const [key, wt] of [[bytes(31, 1), T], [K, bytes(5, 1)], [K, []]] as [number[], number[]][]) {
    const relay = relays[0]!;
    out.push({ fn: "mintRoomLinks", input: { relay: { wsBase: relay.wsBase, httpBase: relay.httpBase, pwaBase: relay.pwaBase ?? null }, roomId: "room", key, writeToken: wt, allowEdit: true }, output: run(() => mintRoomLinks(relay, "room", u8(key)!, u8(wt)!, true)) });
  }

  const view = formatShareLink("room", u8(K)!);
  const full = formatShareLink("room", u8(K)!, u8(T)!);
  const viewSecret = view.slice(5);
  const fullSecret = full.slice(5);
  const parseInputs: string[] = [
    "",
    "   ",
    "noseparator",
    "room.",
    ".secret",
    view,
    full,
    `  ${full}  \n`,
    `wss://relay.corp.internal:8790/r/${view}`,
    `wss://relay.corp.internal:8790///r/${full}`,
    `relay.example.com/r/${view}`,
    `/r/${view}`,
    `a/r/b/r/${view}`,
    `https://relay.example.com/#${full}`,
    `HTTPS://relay.example.com/#${view}`,
    `http://127.0.0.1:8790//#${view}`,
    `Http://x/#${view}`,
    `ftp://x/#${view}`,
    `#${view}`,
    `  #  ${view}`,
    `https://r/#`,
    `https://r/#a#${view}`,
    `wss://r/r/#${view}`,
    `ключ.${viewSecret}`,
    `room.${viewSecret}=`,
    `room.${viewSecret.slice(0, -4)}`,
    view.slice(0, -4),
    `room.${viewSecret.replace(/-/g, "+").replace(/_/g, "/")}`,
    `room.${viewSecret.slice(0, 10)} ${viewSecret.slice(10)}`,
    `room.${fullSecret}AA`,
    `room.sec.ret`,
    `room.ключ`,
    `room.!!!!`,
    `room.A`,
    `a.b.${viewSecret}`,
  ];
  for (const input of parseInputs) out.push({ fn: "parseShareLink", input, output: run(() => parsedJson(parseShareLink(input))) });

  return out;
}
