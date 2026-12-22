// Differential cases for drive_relay_codes: imports the original TS and records inputs plus outputs.
// Encryption draws salt and iv from crypto.getRandomValues; while cases() runs it is swapped for a seeded
// byte stream so the PIN-encrypted bodies (and so the fixture) are commit-stable. Rust then has to DECRYPT
// those TS-made blobs (interop) and round-trip its own. Also writes tests/fixtures/drive_envelope.json.
import {
  appendCode, buildCode, buildFileContent, chooseReconnectLink, DEFAULT_CODE_TTL_MS, fileIsEncrypted,
  latestValidCode, parseCodes, readFileContent, resolveReconnect, type RelayCode,
} from "../../../../desktop/collab/drive_relay_codes.ts";

const c = (ts: number, link: string, expiryMs: number, edit = false, roomId = "r"): RelayCode => ({ ts, roomId, expiryMs, link, edit });

export async function cases(): Promise<unknown[]> {
  const realRandom = crypto.getRandomValues.bind(crypto);
  let seed = 1;
  crypto.getRandomValues = (<T extends ArrayBufferView | null>(arr: T): T => {
    const a = arr as unknown as Uint8Array;
    for (let i = 0; i < a.length; i++) { seed = (Math.imul(seed, 1103515245) + 12345) >>> 0; a[i] = seed >>> 24; }
    return arr;
  }) as typeof crypto.getRandomValues;
  try {
    return await build();
  } finally {
    crypto.getRandomValues = realRandom;
  }
}

async function build(): Promise<unknown[]> {
  const out: unknown[] = [];
  const push = (fn: string, input: unknown, output: unknown): void => { out.push({ fn, input, output }); };

  for (const opts of [
    { allowEdit: false, fullLink: "F", viewLink: "V" },
    { allowEdit: true, fullLink: "F", viewLink: "V" },
    { allowEdit: false, lastWasEdit: true, fullLink: "F", viewLink: "V" },
    { allowEdit: true, viewLink: "V" },
    {},
    { fullLink: "F" },
    { viewLink: "V" },
    { allowEdit: true, fullLink: "", viewLink: "V" },
    { allowEdit: true, fullLink: "", viewLink: "" },
    { fullLink: null, viewLink: null, lastWasEdit: true },
    { allowEdit: false, fullLink: "wss://r/\u00e9\u{1F600}", viewLink: "" },
    { lastWasEdit: false, allowEdit: false, fullLink: "F", viewLink: null },
  ]) push("chooseReconnectLink", opts, chooseReconnectLink(opts));

  for (const [link, edit, roomId, now, ttl] of [
    ["L", false, "r", 1, DEFAULT_CODE_TTL_MS],
    ["wss://relay/r/room.secret.tok", true, "room", 1_700_000_000_000, DEFAULT_CODE_TTL_MS],
    ["", false, "", 0, 0],
    ["\u00e9\u{1F600}/\\", true, "caf\u00e9", 1000, 5000],
    ["L", true, "r", 1.5, 0.25],
    ["L", false, "r", -1000, 10],
    ["L", false, "r", 1e15, 1e15],
    ["L", false, "r", 0, -100],
    ["a b", true, "r r", 123456789, 1],
    ["L", false, "r", 9007199254740991, 0],
  ] as [string, boolean, string, number, number][]) push("buildCode", { link, edit, roomId, now, ttlMs: ttl }, buildCode(link, edit, roomId, now, ttl));

  const base = Array.from({ length: 22 }, (_, i) => c(i + 1, `L${i}`, 100 + i));
  for (const [codes, code, cap] of [
    [[], c(1, "a", 2), 20],
    [base.slice(0, 19), c(99, "new", 100), 20],
    [base.slice(0, 20), c(99, "new", 100), 20],
    [base, c(99, "new", 100), 20],
    [base.slice(0, 5), c(99, "new", 100), 3],
    [base.slice(0, 5), c(99, "new", 100), 1],
    [base.slice(0, 5), c(99, "new", 100), 0],
    [[], c(1, "only", 2), 0],
    [base.slice(0, 3), c(99, "\u00e9", 100), 100],
    [base.slice(0, 2), c(99, "x", 100), 3],
  ] as [RelayCode[], RelayCode, number][]) push("appendCode", { codes, code, cap }, appendCode(codes, code, cap));

  const now = 1_000_000;
  const mixed = [c(now - 5000, "expired", now - 1), c(now - 3000, "older-valid", now + 10_000), c(now - 1000, "freshest", now + 10_000, true)];
  for (const [codes, n] of [
    [mixed, now],
    [[mixed[0]!], now],
    [[], now],
    [[c(5, "eq", now)], now],
    [[c(5, "a", now + 1), c(5, "b", now + 1)], now],
    [[c(6, "later-ts", now + 1), c(5, "first", now + 2)], now],
    [mixed, now + 10_000],
    [mixed, 0],
    [[c(1.5, "frac", 2.5), c(1.25, "x", 9)], 2],
    [[c(-1, "neg", -0.5)], -1],
    [mixed.slice().reverse(), now],
  ] as [RelayCode[], number][]) push("latestValidCode", { codes, now: n }, latestValidCode(codes, n));

  for (const v of [
    [{ ts: 1, roomId: "r", expiryMs: 2, link: "L", edit: false }, { ts: "nope", roomId: "r", expiryMs: 2, link: "L", edit: false }, null, 5, { link: "L" }],
    "x",
    null,
    {},
    [],
    [[], "s", true],
    [{ ts: 1, roomId: "r", expiryMs: 2, link: "L", edit: "false" }],
    [{ ts: 1.5, roomId: "\u00e9", expiryMs: -2, link: "", edit: true, extra: { nested: 1 } }],
    [{ ts: 1, roomId: null, expiryMs: 2, link: "L", edit: false }],
    { 0: { ts: 1, roomId: "r", expiryMs: 2, link: "L", edit: false }, length: 1 },
    [{ ts: 1, roomId: "r", expiryMs: 2, link: "L", edit: false }, { ts: 3, roomId: "q", expiryMs: 4, link: "M", edit: true }],
  ]) push("parseCodes", v, parseCodes(v));

  const codesA = [buildCode("wss://relay/r/room.secret.tok", true, "room", 1_700_000_000_000)];
  const codesB = [c(now - 20_000, "wss://relay/r/old.K", now - 1, false, "old"), buildCode("wss://relay/r/room.KEY.TOKEN", true, "room", now)];
  const codesU = [c(1.5, "caf\u00e9 \u{1F600} \"q\" \\ </script>", 2.25, false, "\u00fc\n")];

  // buildFileContent: plaintext output is deterministic; PIN output comes from the seeded stream (Rust checks it
  // by round trip only, since its own salt/iv are random).
  const bodies: Record<string, string> = {};
  for (const [name, codes, pin] of [
    ["a-none", codesA, null], ["b-none", codesB, null], ["u-none", codesU, null], ["e-none", [], null],
    ["a-emptypin", codesA, ""], ["a-pin", codesA, "4291"], ["b-pin", codesB, "8317"], ["u-pin", codesU, "p\u00efn \u{1F600}"],
    ["e-pin", [], "1"], ["big-none", Array.from({ length: 20 }, (_, i) => c(i * 1e12, `L${i}`, i + 0.5)), null],
  ] as [string, RelayCode[], string | null][]) {
    const text = await buildFileContent(codes, pin);
    bodies[name] = text;
    push("buildFileContent", { codes, pin }, text);
  }

  const tamper = (t: string): string => {
    const o = JSON.parse(t) as { data: string };
    return JSON.stringify({ ...o, data: o.data.slice(0, 40) + (o.data[40] === "A" ? "B" : "A") + o.data.slice(41) });
  };
  const reads: [string, string | null][] = [
    [bodies["a-none"]!, null], [bodies["b-none"]!, "ignored"], [bodies["u-none"]!, null], [bodies["e-none"]!, null],
    [bodies["a-pin"]!, "4291"], [bodies["a-pin"]!, "0000"], [bodies["a-pin"]!, null], [bodies["a-pin"]!, ""],
    [tamper(bodies["a-pin"]!), "4291"], [bodies["u-pin"]!, "p\u00efn \u{1F600}"], [bodies["b-pin"]!, "8317"],
    ["not json", "x"], ["{}", null], ["", null], ["null", null], ["[]", null],
    [JSON.stringify({ v: 1, enc: "none", data: 5 }), null],
    [JSON.stringify({ v: 1, enc: "none", data: "not json" }), null],
    [JSON.stringify({ v: 1, enc: "none", data: "{}" }), null],
    [JSON.stringify({ v: 1, enc: "rot13", data: "[]" }), null],
    [JSON.stringify({ v: 1, enc: "pin", data: "!!!not base64" }), "x"],
    [JSON.stringify({ v: 1, enc: "pin", data: "AAAA" }), "x"],
    [JSON.stringify({ v: 2, enc: "none", data: "[]" }), null],
    [bodies["a-emptypin"]!, null],
  ];
  for (const [text, pin] of reads) push("readFileContent", { text, pin }, await readFileContent(text, pin));

  for (const text of [
    bodies["a-none"]!, bodies["a-pin"]!, "not json", "", "{}", "null", JSON.stringify({ enc: "pin" }),
    JSON.stringify({ enc: "PIN" }), JSON.stringify([{ enc: "pin" }]), JSON.stringify("enc"), JSON.stringify({ enc: "pin", data: 1 }),
  ]) push("fileIsEncrypted", text, fileIsEncrypted(text));

  for (const [text, pin, n] of [
    [bodies["b-none"]!, null, now], [bodies["b-pin"]!, "8317", now], [bodies["b-pin"]!, null, now], [bodies["b-pin"]!, "", now],
    [bodies["b-pin"]!, "0000", now], [bodies["e-none"]!, null, now], ["not json", null, now], [bodies["b-none"]!, null, now + 1e9],
    [bodies["e-pin"]!, "1", now], [bodies["u-none"]!, null, 0], [JSON.stringify({ v: 1, enc: "rot13", data: "[]" }), "x", now],
    [bodies["a-none"]!, "pin-on-plain", 0],
  ] as [string, string | null, number][]) push("resolveReconnect", { text, pin, now: n }, await resolveReconnect(text, pin, n));

  const envelope = { pin: "4291", wrongPin: "0000", text: bodies["a-pin"]!, codes: codesA };
  const dest = new URL("../tests/fixtures/drive_envelope.json", import.meta.url).pathname;
  await Bun.write(dest, JSON.stringify(envelope, null, 2) + "\n");
  return out;
}
