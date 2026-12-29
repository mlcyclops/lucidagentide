// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Cases for creator_registry.ts and cui_policy.ts, written to tests/fixtures/creator_registry.json.
import {
  CREATOR_INTEGRATIONS, creatorRegistryStatus, scanForInlineSecret, validateCreatorEndpoint,
  type CreatorEndpointDef,
} from "../../../../desktop/creator_registry.ts";
import { cuiProviderVerdict, isLoopbackHost } from "../../../../desktop/cui_policy.ts";

const base = { id: "local-comfy", providerId: "comfyui", label: "Workstation ComfyUI", baseUrl: "http://127.0.0.1:8188", zone: "local", enabled: true };
const b64 = "A".repeat(32);

const overrides: Record<string, unknown>[] = [
  {}, { id: "" }, { id: "a" }, { id: "ab" }, { id: "Ab" }, { id: "-ab" }, { id: "a".repeat(49) }, { id: "a".repeat(50) }, { id: "ab\n" },
  { label: "" }, { label: "   " }, { label: "\ufeff" }, { label: "\u0085" }, { label: "x".repeat(80) }, { label: "x".repeat(81) }, { label: "\u{1f600}".repeat(41) },
  { baseUrl: "" }, { baseUrl: undefined }, { baseUrl: "not a url" }, { baseUrl: "ftp://h/x" }, { baseUrl: "file:///etc/passwd" }, { baseUrl: "http://u@h/" }, { baseUrl: "http://:p@h/" }, { baseUrl: "http://@h/" },
  { baseUrl: "HTTPS://H.example:443/a" }, { baseUrl: "localhost:8188" }, { baseUrl: "http://" }, { baseUrl: "  http://127.0.0.1:1  " }, { baseUrl: "http://h:99999" },
  { providerId: "blender", baseUrl: undefined, command: "/usr/bin/blender", args: ["-b"] }, { providerId: "blender", baseUrl: undefined, command: "a;b" },
  { providerId: "blender", baseUrl: undefined, command: "/b", args: ["x|y", "ok", 3, "q'"] }, { providerId: "blender", baseUrl: undefined, command: "" },
  { providerId: "blender" }, { providerId: "elevenlabs", command: "/e" }, { providerId: "nope" }, { providerId: "threejs" }, { providerId: "threejs", baseUrl: undefined },
  { providerId: "unreal", baseUrl: undefined }, { zone: "" }, { zone: "moon" }, { zone: "external" },
  { vaultRef: "" }, { vaultRef: "comfyui_token" }, { vaultRef: "a" }, { vaultRef: "Bearer x" }, { vaultRef: "a".repeat(65) }, { vaultRef: "a".repeat(66) },
  { enclave: true }, { enclave: false }, { enclave: "yes" }, { enclave: 1 }, { enclave: null },
  { workflow: "" }, { workflow: "  " }, { workflow: "{}" }, { workflow: "{" }, { workflow: "1 2" }, { workflow: "\ufeff{}" }, { workflow: "[1e400]" }, { workflow: '"\\ud800"' }, { workflow: "[".repeat(600) + "]".repeat(600) }, { workflow: 5 },
  { workflow: null },
  { label: "key sk-abcdefghijklmnopqrst" }, { label: "sk-short" }, { label: "xi-api-key" }, { label: "Bearer\u00a0abcdefghijkl" }, { label: "Bearer\ufeffabcdefghijkl" }, { label: "Bearer\u0085abcdefghijkl" },
  { label: `${b64}.abcdefghijkl` }, { id: "sk-abcdefghijklmnopqrst" }, { baseUrl: "https://c/?t=sk-abcdefghijklmnopqrst" },
  { providerId: "blender", baseUrl: undefined, command: `/x/${b64}.abcdefghijkl` }, { args: ["sk-abcdefghijklmnopqrst"] },
];

const hosts = ["localhost", "LOCALHOST", " localhost ", "a.localhost", "127.0.0.1", "127.255.255.254", "127.0.0.256", "127.0.0.0001", "127.1", "127.0.0.1.", "[::1]", "::1", "::", "128.0.0.1", "0.0.0.0", "10.0.0.1", "", "localhost.example", "[::ffff:127.0.0.1]"];

const urls = [undefined, "", "  ", "http://127.0.0.1:8188", "http://localhost:8188", "http://[::1]:8188", "ws://127.8.9.10/ws", "http://127.1", "http://0x7f.0.0.1", "http://LOCALHOST", "http://localhost.", "http://192.168.1.20", "http://gpu.internal", "https://c.example", "not a url", "localhost:8188", "foo://127.0.0.1", "http://[::ffff:127.0.0.1]"];
const endpoints = () => [
  undefined,
  { ...base, baseUrl: undefined, command: "/usr/bin/x" },
  { ...base, baseUrl: undefined, command: "" },
  ...urls.flatMap((baseUrl) => ["local", "internal", "external"].flatMap((zone) => [false, true].map((enclave) => ({ ...base, baseUrl, zone, enclave })))),
];

const ep = (o: Record<string, unknown>) => ({ ...base, ...o }) as CreatorEndpointDef;
const contexts: Record<string, { endpoints: CreatorEndpointDef[]; secretPresent: boolean; discovered?: string[] }>[] = [
  {},
  { comfyui: { endpoints: [ep({ id: "lab", baseUrl: "http://10.0.0.9:8188", zone: "internal", vaultRef: "comfyui_token", workflow: "{}" }), ep({})], secretPresent: true, discovered: ["workflow-run", "engine-build", "workflow-run", "image"] } },
  { comfyui: { endpoints: [ep({ enabled: false, baseUrl: "" , command: "" })], secretPresent: true }, drift: { endpoints: [ep({ providerId: "drift", enclave: true })], secretPresent: false } },
  { suno: { endpoints: [ep({ providerId: "suno", zone: "external" })], secretPresent: false, discovered: ["music"] }, "dots-tts": { endpoints: [ep({ providerId: "dots-tts" })], secretPresent: false, discovered: ["tts"] } },
  { "dgx-cad": { endpoints: [ep({ providerId: "dgx-cad", zone: "external" }), ep({ providerId: "dgx-cad", id: "b", zone: "internal" })], secretPresent: false, discovered: [] } },
];

export default function cases(): Record<string, unknown> {
  return {
    catalog: CREATOR_INTEGRATIONS,
    validate: overrides.map((o) => {
      const def = JSON.parse(JSON.stringify(ep(o))) as CreatorEndpointDef;
      return { input: def, output: { ...validateCreatorEndpoint(def), leak: scanForInlineSecret(def) } };
    }),
    loopback: hosts.map((h) => ({ input: h, output: isLoopbackHost(h) })),
    verdict: ["comfyui", "dgx-cad", "threejs"].flatMap((id) => {
      const spec = CREATOR_INTEGRATIONS.find((s) => s.id === id)!;
      return endpoints().map((e) => {
        const def = e === undefined ? null : JSON.parse(JSON.stringify(e));
        return { input: { provider: id, endpoint: def }, output: cuiProviderVerdict(true, spec, def ?? undefined) };
      });
    }),
    status: contexts.flatMap((ctx) => [false, true].map((locked) => ({
      input: { ctx: JSON.parse(JSON.stringify(ctx)), locked },
      output: creatorRegistryStatus(ctx as never, locked),
    }))),
  };
}
