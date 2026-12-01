// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/kgw_assets.test.ts - the Knowledge World asset store: magic-byte typing, caps, content ids,
// confinement (malformed ids, a junction root, a tampered file) and the index round trip.

import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { isKgwAssetId, KGW_ASSET_LIMITS, listAssets, readAsset, removeAsset, saveChatUpload, sniffAsset, storeAsset } from "./kgw_assets.ts";

const base = mkdtempSync(join(tmpdir(), "lucid-kgw-assets-"));
afterAll(() => rmSync(base, { recursive: true, force: true }));
let n = 0;
const freshRoot = (): string => join(base, `root-${++n}`);

const pad = (head: number[], len = 32): Uint8Array => { const b = new Uint8Array(Math.max(len, head.length)); b.set(head); return b; };
const asc = (s: string): number[] => [...s].map((c) => c.charCodeAt(0));
const PNG = pad([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
const JPEG = pad([0xff, 0xd8, 0xff, 0xe0]);
const GIF = pad(asc("GIF89a"));
const WEBP = pad([...asc("RIFF"), 0, 0, 0, 0, ...asc("WEBP")]);
const WAV = pad([...asc("RIFF"), 0, 0, 0, 0, ...asc("WAVE")]);
const OGG = pad(asc("OggS"));
const FLAC = pad(asc("fLaC"));
const M4A = pad([0, 0, 0, 0x20, ...asc("ftypM4A ")]);
const MP3_ID3 = pad(asc("ID3"));
const MP3_SYNC = pad([0xff, 0xfb, 0x90, 0x64]);

describe("sniffAsset", () => {
  test("types each accepted format by its header", () => {
    expect(sniffAsset(PNG)?.mime).toBe("image/png");
    expect(sniffAsset(JPEG)?.mime).toBe("image/jpeg");
    expect(sniffAsset(GIF)?.mime).toBe("image/gif");
    expect(sniffAsset(WEBP)?.mime).toBe("image/webp");
    expect(sniffAsset(WAV)?.mime).toBe("audio/wav");
    expect(sniffAsset(OGG)?.mime).toBe("audio/ogg");
    expect(sniffAsset(FLAC)?.mime).toBe("audio/flac");
    expect(sniffAsset(M4A)?.ext).toBe("m4a");
    expect(sniffAsset(MP3_ID3)?.ext).toBe("mp3");
    expect(sniffAsset(MP3_SYNC)?.ext).toBe("mp3");
  });

  test("refuses svg, html, plain text, a bare RIFF and anything too short", () => {
    const enc = (s: string) => new TextEncoder().encode(s.padEnd(32, " "));
    expect(sniffAsset(enc("<svg xmlns='http://www.w3.org/2000/svg'>"))).toBeNull();
    expect(sniffAsset(enc("<!doctype html><script>"))).toBeNull();
    expect(sniffAsset(enc("hello world"))).toBeNull();
    expect(sniffAsset(pad([...asc("RIFF"), 0, 0, 0, 0, ...asc("AVI ")]))).toBeNull();
    expect(sniffAsset(new Uint8Array([0x89, 0x50]))).toBeNull();
    expect(sniffAsset(pad([0xff, 0xff, 0xff, 0xff]))).toBeNull(); // sync bits but a reserved layer/bitrate
  });
});

describe("storeAsset / listAssets / readAsset / removeAsset", () => {
  test("stores by content id, lists, reads back with the sniffed mime, dedupes, removes", () => {
    const root = freshRoot();
    const r = storeAsset({ kind: "image", name: "C:\\pics\\frame one.png", data: PNG, origin: "painted" }, root, () => 1000);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(isKgwAssetId(r.asset.id)).toBe(true);
    expect(r.asset.id).toMatch(/^[a-f0-9]{24}\.png$/);
    expect(r.asset).toMatchObject({ kind: "image", name: "frame one.png", mime: "image/png", bytes: PNG.byteLength, origin: "painted", createdAt: new Date(1000).toISOString() });

    const again = storeAsset({ kind: "image", name: "other.png", data: PNG }, root, () => 2000);
    expect(again.ok && again.asset.id === r.asset.id && again.asset.name === "frame one.png").toBe(true);

    const song = storeAsset({ kind: "audio", name: "song.mp3", data: MP3_ID3, origin: "elevenlabs-music" }, root, () => 3000);
    expect(song.ok).toBe(true);
    expect(listAssets(undefined, root).map((a) => a.kind)).toEqual(["audio", "image"]); // newest first
    expect(listAssets("image", root)).toHaveLength(1);

    const read = readAsset(r.asset.id, root);
    expect(read?.mime).toBe("image/png");
    expect(read?.data.byteLength).toBe(PNG.byteLength);

    expect(removeAsset(r.asset.id, root)).toBe(true);
    expect(readAsset(r.asset.id, root)).toBeNull();
    expect(listAssets("image", root)).toHaveLength(0);
    expect(removeAsset(r.asset.id, root)).toBe(false);
  });

  test("refuses an unknown type, a kind mismatch and an oversize file", () => {
    const root = freshRoot();
    const svg = new TextEncoder().encode("<svg xmlns='http://www.w3.org/2000/svg'></svg>");
    expect(storeAsset({ kind: "image", name: "x.svg", data: svg }, root).ok).toBe(false);
    const mismatch = storeAsset({ kind: "audio", name: "x.mp3", data: PNG }, root);
    expect(mismatch.ok).toBe(false);
    if (!mismatch.ok) expect(mismatch.error).toMatch(/image/);
    const big = new Uint8Array(KGW_ASSET_LIMITS.imageBytes + 1);
    big.set(PNG.subarray(0, 8));
    const over = storeAsset({ kind: "image", name: "big.png", data: big }, root);
    expect(over.ok).toBe(false);
    if (!over.ok) expect(over.error).toMatch(/limit/);
  });

  test("an empty or hostile name falls back to a kind-based name", () => {
    const r = storeAsset({ kind: "audio", name: "../..", data: WAV }, freshRoot());
    expect(r.ok && r.asset.name).toBe("audio.wav");
  });

  test("malformed ids never reach a path join", () => {
    const root = freshRoot();
    storeAsset({ kind: "image", name: "a.gif", data: GIF }, root);
    for (const bad of ["../assets.json", "assets.json", "ABCDEF0123456789abcdef01.png", "0123456789abcdef01234567.svg", ""]) {
      expect(readAsset(bad, root)).toBeNull();
      expect(removeAsset(bad, root)).toBe(false);
    }
  });

  test("a file whose bytes were swapped after storing is not served", () => {
    const root = freshRoot();
    const r = storeAsset({ kind: "image", name: "a.jpg", data: JPEG }, root);
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    writeFileSync(join(root, r.asset.id), "<html><script>alert(1)</script></html>".padEnd(40, " "));
    expect(readAsset(r.asset.id, root)).toBeNull();
  });

  test("a tampered index entry is dropped, not trusted", () => {
    const root = freshRoot();
    mkdirSync(root, { recursive: true });
    writeFileSync(join(root, "assets.json"), JSON.stringify({ assets: [{ id: "../../evil", kind: "image", name: "x", mime: "text/html", bytes: 1, createdAt: "" }] }));
    expect(listAssets(undefined, root)).toEqual([]);
  });

  test("saveChatUpload streams a .zip or .json export to a random confined name", async () => {
    const root = freshRoot();
    const stream = (...parts: string[]) => new Blob(parts).stream() as ReadableStream<Uint8Array>;
    const zip = await saveChatUpload(stream("PK\u0003\u0004", "rest of the zip"), "export.ZIP", root);
    expect(zip.ok).toBe(true);
    if (zip.ok) { expect(zip.path.startsWith(root)).toBe(true); expect(zip.path).toMatch(/[a-f0-9]{24}\.zip$/); expect(readFileSync(zip.path, "utf8")).toContain("rest of the zip"); }
    const json = await saveChatUpload(stream("\ufeff  {\"conversations\": []}"), "prod-grok-backend.json", root);
    expect(json.ok).toBe(true);
  });

  test("saveChatUpload refuses another extension, a mismatched header, an empty body and an oversize one", async () => {
    const root = freshRoot();
    const stream = (s: string) => new Blob([s]).stream() as ReadableStream<Uint8Array>;
    expect((await saveChatUpload(stream("<html>"), "page.html", root)).ok).toBe(false);
    expect((await saveChatUpload(stream("not a zip at all"), "export.zip", root)).ok).toBe(false);
    expect((await saveChatUpload(stream("<html></html>"), "export.json", root)).ok).toBe(false);
    expect((await saveChatUpload(stream(""), "export.json", root)).ok).toBe(false);
    const big = await saveChatUpload(stream(`[${"1,".repeat(100)}1]`), "export.json", root, 50);
    expect(big.ok).toBe(false);
    if (!big.ok) expect(big.error).toMatch(/limit/);
    expect(readdirSync(root)).toEqual([]); // every refusal deleted its partial file
  });

  test("dev.ts wiring: UI-token-only routes, the asset GET kept out of AGENT_ROUTES, music gated before it is sent", () => {
    const dev = readFileSync(join(import.meta.dir, "dev.ts"), "utf8");
    for (const r of ['"/api/kgw/asset" && req.method === "POST"', '"/api/kgw/assets" && req.method === "GET"', '"/api/kgw/asset" && req.method === "GET"', '"/api/kgw/asset/remove"', '"/api/kgw/music"', '"/api/kgw/chat-file"', '"/api/kgw/system"'])
      expect(dev).toContain(`if (p === ${r}`);
    const queryRoutes = dev.slice(dev.indexOf("const QUERY_TOKEN_ROUTES"), dev.indexOf("const AGENT_ROUTES"));
    expect(queryRoutes).toContain('"/api/kgw/asset",');
    for (const r of ["/api/kgw/assets", "/api/kgw/asset/remove", "/api/kgw/music", "/api/kgw/chat-file", "/api/kgw/system"]) expect(queryRoutes).not.toContain(`"${r}"`);
    const agentLine = dev.slice(dev.indexOf("const AGENT_ROUTES"), dev.indexOf("\n", dev.indexOf("const AGENT_ROUTES")));
    expect(agentLine).toContain('r !== "/api/kgw/asset"');
    const musicStart = dev.indexOf('if (p === "/api/kgw/music"');
    const music = dev.slice(musicStart, dev.indexOf("elevenLabsMusic(", musicStart));
    expect(music).toContain("ELEVENLABS_API_KEY");
    expect(music).toContain('voiceLockdownRefusal("music"');
    expect(music).toContain("scanAndDecide(agentScanner(), prompt)");
    expect(music).toContain("prompt.length > 600");
    const getStart = dev.indexOf('if (p === "/api/kgw/asset" && req.method === "GET"');
    const get = dev.slice(getStart, dev.indexOf("\n      }", getStart));
    expect(get).toContain('"x-content-type-options": "nosniff"');
    expect(get).toContain(`"content-security-policy": "default-src 'none'"`);
    expect(get).toContain('"cache-control": "private, max-age=3600"');
  });

  test("a root that is a link or junction is never written through", () => {
    const target = join(base, "elsewhere");
    mkdirSync(target, { recursive: true });
    const link = join(base, "linked-root");
    symlinkSync(target, link, "junction");
    const r = storeAsset({ kind: "audio", name: "a.ogg", data: OGG }, link);
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error).toMatch(/link/);
    expect(listAssets(undefined, link)).toEqual([]);
  });
});
