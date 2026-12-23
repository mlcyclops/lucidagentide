// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_drift (see tests/differential.rs).
import {
  DriftClient, defaultDriftExePaths, driftSessionPath, parseDriftSession, planDriftLibraryImport,
} from "../../../../../desktop/creator_drift.ts";

export default async function cases(): Promise<Record<string, unknown[]>> {
  const envs: Record<string, string>[] = [{}, { DRIFT_MCP_SESSION_PATH: "  /s.json " }, { DRIFT_MCP_SESSION_PATH: "  " }, { XDG_RUNTIME_DIR: " /run/u// " }, { XDG_RUNTIME_DIR: "/" }, { LOCALAPPDATA: "C:\\L\\\\" }, { HOME: "/h//" }, { HOME: " " }];
  const paths = envs.flatMap((env) => ["win32", "darwin", "linux", "freebsd"].map((platform) => ({ env, platform, home: "/home/x\\/" })));
  const sessions = [
    "", "{", "null", "[]", "1", "{}",
    ...[1, 4731, 65535, 65536, 0, -1, 1.5, 4731.0, "4731"].map((port) => JSON.stringify({ port, token: "t", pid: 2 })),
    ...[0, -3, 1.5, 7, "7"].map((pid) => JSON.stringify({ port: 1, token: "t", pid })),
    ...["", "  ", " tk ", 5].map((token) => JSON.stringify({ port: 1, token, pid: 2 })),
    ...["", "  ", " http://localhost:9/x ", "http://[::1]:9/mcp", "http://127.1:9/", "https://127.0.0.1:9/mcp", "http://10.0.0.1/", "http://localhost.evil/", "nonsense", 5, "HTTP://LOCALHOST:80/"].map((url) => JSON.stringify({ port: 1, token: "t", pid: 2, url })),
    '\ufeff{"port":1,"token":"t","pid":2}',
  ];
  const magic = [[0, 0, 0, 24, 102, 116, 121, 112], [0x1a, 0x45, 0xdf, 0xa3], [0x47, 0x49, 0x46, 0x38], [0x89, 0x50, 0x4e, 0x47], [1, 2, 3], []];
  const imports = ["", "  ", "a.mp4", "/a", " C:\\a ", "c:/a", "\\\\s\\a", "\\a", "C:a", "1:\\a"].flatMap((path) => magic.map((bytes) => ({ path, bytes })));
  const replies: { status: number; body: string }[] = [
    { status: 200, body: JSON.stringify({ result: { content: [{ type: "text", text: "plain" }, { type: "text", text: "two" }, { type: "image", data: "AA" }, { type: "image" }, { type: "other" }] } }) },
    { status: 200, body: JSON.stringify({ result: { content: [{ type: "text", text: '{"ok":false}' }] } }) },
    { status: 200, body: JSON.stringify({ result: { content: [{ type: "text", text: '{"ok":false,"error":"  e\\u0001 ","detail":"d"}' }] } }) },
    { status: 200, body: JSON.stringify({ result: { isError: "yes", content: "x" } }) },
    { status: 200, body: JSON.stringify({ result: null }) },
    { status: 200, body: JSON.stringify({ error: "bad thing" }) },
    { status: 200, body: JSON.stringify({ error: { code: 1.5 } }) },
    { status: 200, body: JSON.stringify({ error: { message: "m".repeat(300), code: -32000 } }) },
    { status: 200, body: JSON.stringify({ error: false, result: {} }) },
    { status: 500, body: JSON.stringify({ error: " boom\n" }) }, { status: 500, body: "nope" }, { status: 404, body: "{}" }, { status: 401, body: "" }, { status: 403, body: "{}" },
    { status: 200, body: "\ufeff" + JSON.stringify({ result: { content: [] } }) },
  ];
  const calls = [];
  for (const reply of replies) {
    const client = new DriftClient({ baseUrl: "http://127.0.0.1:1", token: "t", fetchImpl: async () => new Response(reply.body, { status: reply.status }) });
    calls.push({ input: reply, output: await client.call(" tool ", {}) });
  }
  return {
    path: paths.map((p) => ({ input: p, output: driftSessionPath(p.env, p.platform, p.home) })),
    exes: envs.flatMap((env) => ["win32", "darwin", "linux"].map((platform) => ({ input: { env, platform }, output: defaultDriftExePaths(platform, env) }))),
    session: sessions.map((text) => ({ input: text, output: parseDriftSession(text) })),
    library: imports.map((i) => ({ input: i, output: planDriftLibraryImport(i.path, Uint8Array.from(i.bytes)) })),
    call: calls,
  };
}
