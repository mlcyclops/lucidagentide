// Differential cases for drive_file: imports the original TS and records inputs plus outputs.
// Each case scripts the replies the injected fetch returns (in order) and records every request the client
// made. A reply is { status, body } or { reject: "message" } (a fetch rejection). The multipart boundary is
// random, so it is replaced by the literal "<BOUNDARY>" in the recorded content-type header and body.
import {
  createRelayFile, ensureRelayFile, findRelayFile, readRelayFile, shareRelayFile, updateRelayFile, type FetchLike,
} from "../../../../desktop/collab/drive_file.ts";

type Reply = { status: number; body: string } | { reject: string };
interface Rec { method: string; url: string; headers: [string, string][]; body: string | null }

function mock(replies: Reply[]): { fetch: FetchLike; calls: Rec[] } {
  const calls: Rec[] = [];
  let i = 0;
  const fetch: FetchLike = async (url, init) => {
    const h = (init?.headers ?? {}) as Record<string, string>;
    const ct = h["content-type"] ?? "";
    const m = /boundary=(lucidrelay[0-9a-z]*)/.exec(ct);
    const scrub = (s: string): string => (m ? s.split(m[1]!).join("<BOUNDARY>") : s);
    const headers = Object.entries(h).map(([k, v]) => [k.toLowerCase(), scrub(v)] as [string, string]);
    headers.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0));
    calls.push({ method: init?.method ?? "GET", url, headers, body: init?.body == null ? null : scrub(String(init.body)) });
    const r = replies[i++] ?? { status: 500, body: "" };
    if ("reject" in r) throw new Error(r.reject);
    return new Response(r.body, { status: r.status });
  };
  return { fetch, calls };
}

async function run(fn: string, input: Record<string, unknown>, replies: Reply[]): Promise<unknown> {
  const m = mock(replies);
  const tok = input.token as string;
  let output: unknown;
  try {
    switch (fn) {
      case "findRelayFile": output = { ok: await findRelayFile(tok, input.name as string, m.fetch) }; break;
      case "createRelayFile": output = { ok: await createRelayFile(tok, input.name as string, input.content as string, m.fetch) }; break;
      case "readRelayFile": output = { ok: await readRelayFile(tok, input.fileId as string, m.fetch) }; break;
      case "updateRelayFile": await updateRelayFile(tok, input.fileId as string, input.content as string, m.fetch); output = { ok: null }; break;
      case "shareRelayFile":
        await shareRelayFile(tok, input.fileId as string, input.email as string, m.fetch, input.role as "reader" | "writer");
        output = { ok: null };
        break;
      case "ensureRelayFile": output = { ok: await ensureRelayFile(tok, input.name as string, input.content as string, m.fetch) }; break;
      default: throw new Error(`unknown fn ${fn}`);
    }
  } catch (e) {
    output = { error: true, message: (e as Error).message };
  }
  return { fn, input, replies, requests: m.calls, output };
}

const ok = (body: string, status = 200): Reply => ({ status, body });
const files = (...ids: unknown[]): string => JSON.stringify({ files: ids.map((id) => ({ id, name: "n" })) });

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [];
  const t = "tok";
  // findRelayFile
  for (const [name, replies] of [
    ["lucid_relay_codes", [ok(files("file123"))]],
    ["lucid_relay_codes", [ok(files())]],
    ["lucid_relay_codes", [ok(files("a", "b"))]],
    ["x", [ok("nope", 403)]],
    ["x", [ok("", 500)]],
    ["x", [ok("not json")]],
    ["x", [ok("null")]],
    ["x", [ok(JSON.stringify({ files: "nope" }))]],
    ["x", [ok(files(42))]],
    ["x", [ok(JSON.stringify({ files: [null] }))]],
    ["x", [ok(JSON.stringify({}))]],
    ["caf\u00e9 \u{1F600} a/b?c&d=e#f", [ok(files("u1"))]],
    ["it's \"quoted\" +%", [ok(files("q1"), 299)]],
    ["", [ok(files(""))]],
    ["x", [{ reject: "network down" }]],
  ] as [string, Reply[]][]) out.push(await run("findRelayFile", { token: t, name }, replies));
  // createRelayFile
  for (const [name, content, replies] of [
    ["lucid_relay_codes", '{"v":1}', [ok(JSON.stringify({ id: "new1" }))]],
    ["lucid_relay_codes", "", [ok(JSON.stringify({ id: "e" }), 201)]],
    ["n", "{}", [ok(JSON.stringify({}))]],
    ["n", "{}", [ok(JSON.stringify({ id: 7 }))]],
    ["n", "{}", [ok("garbage")]],
    ["n", "{}", [ok("x", 403)]],
    ["n", "{}", [ok("x", 500)]],
    ["n", "{}", [{ reject: "socket hang up" }]],
    ["caf\u00e9 \u{1F600}", "\u00fcnicode \r\n body", [ok(JSON.stringify({ id: "u" }))]],
    ["a\"b\\c", "--lucidrelay", [ok(JSON.stringify({ id: "esc" }))]],
    ["n", "{}", [ok("null")]],
  ] as [string, string, Reply[]][]) out.push(await run("createRelayFile", { token: t, name, content }, replies));
  // readRelayFile
  for (const [fileId, replies] of [
    ["f1", [ok("FILEBODY")]],
    ["f1", [ok("")]],
    ["f1", [ok("x", 404)]],
    ["f1", [ok("x", 300)]],
    ["a/b?c#d e", [ok("ok")]],
    ["caf\u00e9\u{1F600}", [ok("\u00fcnicode \u{1F600}")]],
    ["", [ok("empty id")]],
    ["f1", [{ reject: "timeout" }]],
    ["f1", [ok("x", 599)]],
    ["!'()*~-_.", [ok("reserved")]],
  ] as [string, Reply[]][]) out.push(await run("readRelayFile", { token: "t\u00e9", fileId }, replies));
  // updateRelayFile
  for (const [fileId, content, replies] of [
    ["f1", '{"v":1,"enc":"pin"}', [ok("{}")]],
    ["f1", "", [ok("")]],
    ["f1", "x", [ok("x", 400)]],
    ["f1", "x", [ok("x", 503)]],
    ["a/b?c", "\u00fcnicode", [ok("{}")]],
    ["caf\u00e9", "x", [ok("{}", 204)]],
    ["", "x", [ok("{}")]],
    ["f1", "x", [{ reject: "boom" }]],
    ["f1", "line1\nline2", [ok("{}")]],
    ["%2F", "x", [ok("{}")]],
  ] as [string, string, Reply[]][]) out.push(await run("updateRelayFile", { token: t, fileId, content }, replies));
  // shareRelayFile
  for (const [fileId, email, role, replies] of [
    ["f1", "dana@team.io", "writer", [ok(JSON.stringify({ id: "perm1" }))]],
    ["f1", "dana@team.io", "reader", [ok(JSON.stringify({ id: "perm1" }))]],
    ["f1", "x@y.com", "writer", [ok("no", 400)]],
    ["f1", "x@y.com", "reader", [ok("no", 403)]],
    ["a/b", "j\u00fcrgen@b\u00fccher.de", "writer", [ok("{}")]],
    ["f1", "", "reader", [ok("{}")]],
    ["f1", "q\"uote@x.io", "writer", [ok("{}")]],
    ["f1", "x@y.com", "writer", [{ reject: "dns" }]],
    ["", "x@y.com", "writer", [ok("{}")]],
    ["caf\u00e9", "\u{1F600}@x.io", "reader", [ok("{}", 299)]],
  ] as [string, string, string, Reply[]][]) out.push(await run("shareRelayFile", { token: t, fileId, email, role }, replies));
  // ensureRelayFile
  for (const [name, content, replies] of [
    ["lucid_relay_codes", "{}", [ok(files("exists"))]],
    ["lucid_relay_codes", "{}", [ok(files()), ok(JSON.stringify({ id: "made" }))]],
    ["n", "{}", [ok("x", 500)]],
    ["n", "{}", [ok(files()), ok("x", 500)]],
    ["n", "{}", [ok(files()), ok("{}")]],
    ["n", "{}", [ok("garbage"), ok(JSON.stringify({ id: "made2" }))]],
    ["n", "{}", [{ reject: "offline" }]],
    ["n", "{}", [ok(files()), { reject: "offline2" }]],
    ["caf\u00e9", "\u00fc", [ok(files()), ok(JSON.stringify({ id: "u" }))]],
    ["n", "", [ok(files(""))]],
    ["n", "{}", [ok(files(1)), ok(JSON.stringify({ id: "made3" }))]],
  ] as [string, string, Reply[]][]) out.push(await run("ensureRelayFile", { token: t, name, content }, replies));
  return out;
}
