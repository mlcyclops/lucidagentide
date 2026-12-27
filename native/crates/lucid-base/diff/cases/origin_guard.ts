// Differential cases for desktop/origin_guard.ts. Output: { <fn>: [{ input, output }] }.
// reqShape takes a fetch Request (listed in diffskip); the rest are pure.
import { apiAuthorized, hostAllowed, isAllowedRequest, isEngineDocument, tokenValid } from "../../../../../desktop/origin_guard.ts";

const P = 5319;

export function cases(): unknown {
  const hosts: [string | null, number][] = [
    [`localhost:${P}`, P], [`127.0.0.1:${P}`, P], [`[::1]:${P}`, P], [`LOCALHOST:${P}`, P], [`LocalHost:${P}`, P],
    [`evil.example:${P}`, P], [`localhost:${P + 1}`, P], [null, P], ["", P], ["localhost", P], [`localhost:${P} `, P],
    [`127.0.0.1:0${P}`, P], ["localhost:80", 80], ["[::1]:1", 1], [`[0:0:0:0:0:0:0:1]:${P}`, P], [`lócalhost:${P}`, P],
    [`localhost.:${P}`, P], ["localhost:65535", 65535],
  ];
  const host = hosts.map(([h, port]) => ({ input: { host: h, port }, output: hostAllowed(h, port) }));

  const LH = `localhost:${P}`;
  const JSONCT = "application/json";
  const reqs: { method: string; host: string | null; origin: string | null; contentType: string | null; port?: number }[] = [
    { method: "GET", host: LH, origin: null, contentType: null },
    { method: "get", host: LH, origin: "https://evil.example", contentType: null },
    { method: "HEAD", host: LH, origin: null, contentType: null },
    { method: "OPTIONS", host: `evil.example:${P}`, origin: null, contentType: null },
    { method: "Options", host: LH, origin: null, contentType: null },
    { method: "POST", host: LH, origin: `http://localhost:${P}`, contentType: JSONCT },
    { method: "POST", host: LH, origin: "https://evil.example", contentType: JSONCT },
    { method: "POST", host: LH, origin: `http://localhost:${P}`, contentType: "application/x-www-form-urlencoded" },
    { method: "POST", host: `127.0.0.1:${P}`, origin: null, contentType: "application/json; charset=utf-8" },
    { method: "POST", host: LH, origin: "::not a url::", contentType: JSONCT },
    { method: "POST", host: LH, origin: "null", contentType: JSONCT },
    { method: "POST", host: LH, origin: "", contentType: JSONCT },
    { method: "POST", host: LH, origin: `https://localhost:${P}`, contentType: JSONCT },
    { method: "POST", host: LH, origin: `http://LOCALHOST:${P}/some/path?q=1#f`, contentType: JSONCT },
    { method: "POST", host: LH, origin: `HTTP://127.0.0.1:${P}`, contentType: JSONCT },
    { method: "POST", host: LH, origin: `http://[::1]:${P}`, contentType: JSONCT },
    { method: "POST", host: LH, origin: `http://user:pw@localhost:${P}`, contentType: JSONCT },
    { method: "POST", host: LH, origin: `http://localhost:0${P}`, contentType: JSONCT },
    { method: "POST", host: LH, origin: "http://localhost:99999", contentType: JSONCT },
    { method: "POST", host: LH, origin: ` http://localhost:${P} `, contentType: JSONCT },
    { method: "POST", host: "localhost:80", origin: "http://localhost:80", contentType: JSONCT, port: 80 },
    { method: "POST", host: "localhost:80", origin: "http://localhost", contentType: JSONCT, port: 80 },
    { method: "POST", host: "localhost:443", origin: "https://localhost:443", contentType: JSONCT, port: 443 },
    { method: "POST", host: "localhost:443", origin: "http://localhost:443", contentType: JSONCT, port: 443 },
    { method: "POST", host: LH, origin: null, contentType: "Application/JSON" },
    { method: "POST", host: LH, origin: null, contentType: "text/plain; application/json" },
    { method: "POST", host: LH, origin: null, contentType: null },
    { method: "POST", host: LH, origin: null, contentType: "" },
    { method: "DELETE", host: null, origin: null, contentType: JSONCT },
    { method: "PUT", host: LH, origin: `http://localhost:${P + 1}`, contentType: JSONCT },
    { method: "", host: LH, origin: null, contentType: JSONCT },
    { method: "POST", host: LH, origin: "file:///etc/passwd", contentType: JSONCT },
    { method: "POST", host: LH, origin: `http://évil.localhost:${P}`, contentType: JSONCT },
  ];
  const allowed = reqs.map((r) => ({ input: { ...r, port: r.port ?? P }, output: isAllowedRequest(r, r.port ?? P) }));

  const T = "a".repeat(64);
  const tokens: [string | null, string][] = [
    [T, T], ["b".repeat(64), T], ["a".repeat(63), T], [null, T], ["", T], ["anything", ""], ["", ""], [null, ""],
    ["é", "é"], ["é", "e"], ["😀", "😀"], ["😀x", "😀"], ["ab", "ba"], ["A".repeat(64), T], [T + " ", T],
  ];
  const token = tokens.map(([provided, expected]) => ({ input: { provided, expected }, output: tokenValid(provided, expected) }));

  const UI = "u".repeat(64), AG = "a".repeat(64), BAD = "x".repeat(64);
  const queryRoutes = ["/api/preview/serve", "/api/sandbox/grant", "/api/kb/retrieve"];
  const agentRoutes = ["/api/sandbox/grant", "/api/kb/retrieve", "/api/lane/say"];
  const controllerRoutes = ["/api/ctrl/status", "/api/sandbox/grant"];
  const channelRoutes = ["/api/lane/say"];
  type Auth = { path: string; headerToken: string | null; queryToken: string | null; agentToken?: string; ctrl?: boolean; controllerAuthorized?: boolean; channelAuthorized?: boolean; chan?: boolean };
  const auths: Auth[] = [
    { path: "/api/security/approve", headerToken: UI, queryToken: null },
    { path: "/api/preview/serve", headerToken: null, queryToken: UI },
    { path: "/api/security/approve", headerToken: null, queryToken: UI },
    { path: "/api/sandbox/grant", headerToken: null, queryToken: AG },
    { path: "/api/kb/retrieve", headerToken: AG, queryToken: null },
    { path: "/api/settings", headerToken: AG, queryToken: null },
    { path: "/api/preview/serve", headerToken: null, queryToken: AG },
    { path: "/api/lane/say", headerToken: null, queryToken: AG },
    { path: "/api/sandbox/grant", headerToken: null, queryToken: null },
    { path: "/api/sandbox/grant", headerToken: BAD, queryToken: null },
    { path: "/api/sandbox/grant", headerToken: "", queryToken: "", agentToken: "" },
    { path: "/api/ctrl/status", headerToken: null, queryToken: null, ctrl: true, controllerAuthorized: true },
    { path: "/api/ctrl/status", headerToken: null, queryToken: null, ctrl: true, controllerAuthorized: false },
    { path: "/api/ctrl/status", headerToken: UI, queryToken: null, ctrl: true },
    { path: "/api/sandbox/grant", headerToken: AG, queryToken: null, ctrl: true },
    { path: "/api/sandbox/grant", headerToken: AG, queryToken: null, ctrl: false },
    { path: "/api/lane/say", headerToken: null, queryToken: null, channelAuthorized: true, chan: true },
    { path: "/api/kb/retrieve", headerToken: AG, queryToken: null, channelAuthorized: true, chan: true },
    { path: "/api/lane/say", headerToken: null, queryToken: null, channelAuthorized: true, chan: false },
    { path: "/api/settings", headerToken: null, queryToken: null, channelAuthorized: true, chan: true },
    { path: "/API/SANDBOX/GRANT", headerToken: AG, queryToken: null },
  ];
  const api = auths.map((a) => ({
    input: a,
    output: apiAuthorized({
      path: a.path, headerToken: a.headerToken, queryToken: a.queryToken, uiToken: UI, agentToken: a.agentToken ?? AG,
      queryRoutes: new Set(queryRoutes), agentRoutes: new Set(agentRoutes),
      ...(a.ctrl ? { controllerRoutes: new Set(controllerRoutes) } : {}),
      ...(a.controllerAuthorized !== undefined ? { controllerAuthorized: a.controllerAuthorized } : {}),
      ...(a.channelAuthorized !== undefined ? { channelAuthorized: a.channelAuthorized } : {}),
      ...(a.chan ? { channelRoutes: new Set(channelRoutes) } : {}),
    }),
  }));

  const urls: [string | null, number][] = [
    ["http://localhost:5319/", 5319], ["http://127.0.0.1:5319/index.html", 5319], ["http://localhost:5320/", 5319],
    ["https://localhost:5319/", 5319], ["http://evil.example/", 5319], ["", 5319], [null, 5319], ["not a url", 5319],
    ["http://LOCALHOST:5319/", 5319], ["HTTP://localhost:5319", 5319], ["http://localhost:80/", 80], ["http://localhost/", 80],
    ["http://user:pw@localhost:5319/x?y#z", 5319], ["http://localhost:05319/", 5319], ["http://localhost:65536/", 5319],
    [" http://localhost:5319/ ", 5319], ["http://[::1]:5319/", 5319], ["http://localhost.:5319/", 5319],
    ["http://127.0.0.1:5319", 5319], ["ws://localhost:5319/", 5319], ["file:///tmp/x.html", 5319],
    ["http://localhost:5319?q=1", 5319], ["http://localhost:5319#frag", 5319], ["http://lócalhost:5319/", 5319],
    ["http://localhost:1/", 1],
  ];
  const engineDoc = urls.map(([url, port]) => ({ input: { url, port }, output: isEngineDocument(url, port) }));

  return { hostAllowed: host, isAllowedRequest: allowed, tokenValid: token, apiAuthorized: api, isEngineDocument: engineDoc };
}
