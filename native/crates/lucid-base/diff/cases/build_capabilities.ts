// Differential cases for desktop/build_capabilities.ts. Output: { <fn>: [{ input, output }] }.
// Byte inputs are hex strings; a ReadRange is an in-memory map { path: hex }.
import {
  BUILD_CAPABILITIES_ENV, BUILD_CAPABILITIES_PACKAGE_KEY, engineBuildCapabilitiesEnv, isBuildCapability,
  normalizeBuildCapabilities, packageJsonFromAsar, packagedBuildCapabilities, parseBuildCapabilitiesList,
  resolveBuildCapabilities, resolveEngineBuildCapabilities, stampedPackageJson, type BuildCapability, type ReadRange,
} from "../../../../../desktop/build_capabilities.ts";

const enc = (s: string): Uint8Array => new TextEncoder().encode(s);
const hex = (b: Uint8Array): string => Buffer.from(b).toString("hex");
const unhex = (h: string): Uint8Array => new Uint8Array(Buffer.from(h, "hex"));

/** The asar layout of build_capabilities.test.ts, with raw table entries so malformed entries can be built. */
function asarRaw(entries: Record<string, unknown> | null, bodies: Uint8Array, o: { magic?: number; headerSize?: number; strLen?: number; table?: string } = {}): Uint8Array {
  const json = enc(o.table ?? JSON.stringify({ files: entries }));
  const padded = (json.byteLength + 3) & ~3;
  const headerSize = 8 + padded;
  const out = new Uint8Array(8 + headerSize + bodies.byteLength);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, o.magic ?? 4, true);
  dv.setUint32(4, o.headerSize ?? headerSize, true);
  dv.setUint32(8, headerSize - 4, true);
  dv.setUint32(12, o.strLen ?? json.byteLength, true);
  out.set(json, 16);
  out.set(bodies, 8 + headerSize);
  return out;
}
function asar(files: Record<string, string | Uint8Array>, o: { unpacked?: string } = {}): Uint8Array {
  const table: Record<string, unknown> = {};
  const parts: Uint8Array[] = [];
  let at = 0;
  for (const [name, text] of Object.entries(files)) {
    const b = typeof text === "string" ? enc(text) : text;
    table[name] = { size: b.byteLength, offset: String(at), ...(o.unpacked === name ? { unpacked: true } : {}) };
    parts.push(b);
    at += b.byteLength;
  }
  return asarRaw(table, Buffer.concat(parts));
}
const memRead = (fs: Record<string, string>): ReadRange => (path, offset, length) => {
  const h = fs[path];
  if (h === undefined) return null;
  const f = unhex(h);
  return f.subarray(offset, Math.min(f.byteLength, offset + length));
};
const stamped = (caps: unknown): string => JSON.stringify({ name: "lucidagentide", lucidBuildFlavor: "agent", [BUILD_CAPABILITIES_PACKAGE_KEY]: caps });

export function cases(): unknown {
  const isCap = ["github", "Github", " github", "", "terminal", "remoteChanges", "phonePush", "phonepush", "gítHub", "shell", "terminal\n", "worktreeSetup"]
    .map((input) => ({ input, output: isBuildCapability(input) }));

  const normalize = [
    [], ["github"], [" terminal ", "github"], ["GITHUB"], ["remoteChanges", "terminal", "externalAgents", "jobPrecheck", "worktreeSetup", "coordinator", "gitPush", "phonePush", "linear", "github"],
    ["github", "github", "github"], [7, null, {}, "linear", true, ["github"]], "github", { github: true }, null, 5, ["\tlinear\n"], ["\u00a0github"], ["github\u3000"], ["git hub", "gitPush"],
  ].map((input) => ({ input, output: normalizeBuildCapabilities(input) }));

  const parseList = [
    "", "github", "terminal, github,,bogus,terminal", " , ", "GITHUB", "remoteChanges,terminal,externalAgents,jobPrecheck,worktreeSetup,coordinator,gitPush,phonePush,linear,github",
    "linear;github", null, "github,github", "remoteChanges ,  jobPrecheck", "\u00a0linear\u00a0,é",
  ].map((input) => ({ input, output: parseBuildCapabilitiesList(input ?? undefined) }));

  const packaged = [
    null, "", "null", "[]", "{}", "123", "\"str\"", "{ not json", stamped(["github", "terminal"]), stamped("github"), stamped([]), stamped(null),
    `{"lucidBuildCapabilities":["github"],"lucidBuildCapabilities":["linear"]}`, ` \n{"lucidBuildCapabilities":["terminal"]}\n `,
    `\ufeff{"lucidBuildCapabilities":["terminal"]}`, `{"lucidBuildCapabilities":["gitPush","b\\u0061d","\\u0067ithub"]}`, stamped(["linear", 1, null]),
  ].map((input) => ({ input, output: packagedBuildCapabilities(input) }));

  const resolve = [
    { packaged: true, packageJson: stamped(["linear"]), env: { [BUILD_CAPABILITIES_ENV]: "terminal" } },
    { packaged: true, packageJson: null, env: { [BUILD_CAPABILITIES_ENV]: "terminal" } },
    { packaged: true, packageJson: "{bad", env: null },
    { packaged: true, packageJson: stamped(["github", "coordinator", "github"]), env: {} },
    { packaged: false, packageJson: stamped(["linear"]), env: { [BUILD_CAPABILITIES_ENV]: "terminal,github" } },
    { packaged: false, packageJson: null, env: null },
    { packaged: false, packageJson: null, env: {} },
    { packaged: false, packageJson: null, env: { [BUILD_CAPABILITIES_ENV]: "" } },
    { packaged: false, packageJson: null, env: { lucid_build_capabilities: "github" } },
    { packaged: false, packageJson: null, env: { [BUILD_CAPABILITIES_ENV]: " linear , bogus" } },
    { packaged: true, packageJson: stamped("linear"), env: null },
  ].map((input) => ({ input, output: resolveBuildCapabilities(input) }));

  const engineEnv = [
    [], ["github"], ["terminal", "github", "terminal"], ["remoteChanges", "github"], ["linear", "linear"],
    ["externalAgents", "jobPrecheck", "worktreeSetup"], ["coordinator", "gitPush", "phonePush"],
    ["remoteChanges", "terminal", "externalAgents", "jobPrecheck", "worktreeSetup", "coordinator", "gitPush", "phonePush", "linear", "github"],
    ["phonePush"], ["terminal"],
  ].map((input) => ({ input, output: engineBuildCapabilitiesEnv(input as BuildCapability[])[BUILD_CAPABILITIES_ENV] }));

  const pkg = stamped(["github"]);
  const body = enc(pkg);
  const asarCases: { name: string; bytes: Uint8Array }[] = [
    { name: "valid", bytes: asar({ "package.json": pkg, "dist/main.js": "x" }) },
    { name: "valid-second", bytes: asar({ "dist/main.js": "xyz", "package.json": pkg }) },
    { name: "missing", bytes: asar({ "dist/main.js": "x" }) },
    { name: "unpacked", bytes: asar({ "package.json": pkg }, { unpacked: "package.json" }) },
    { name: "truncated", bytes: asar({ "package.json": pkg }).subarray(0, 40) },
    { name: "short-size", bytes: asar({ "package.json": pkg }).subarray(0, 7) },
    { name: "not-asar", bytes: enc("not an asar at all") },
    { name: "empty", bytes: new Uint8Array(0) },
    { name: "magic-5", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0" } }, body, { magic: 5 }) },
    { name: "header-7", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0" } }, body, { headerSize: 7 }) },
    { name: "header-too-big", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0" } }, body, { headerSize: 64 * 1024 * 1024 + 1 }) },
    { name: "strlen-too-big", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0" } }, body, { strLen: 100000 }) },
    { name: "offset-abc", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "abc" } }, body) },
    { name: "offset-empty", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "" } }, body) },
    { name: "offset-number", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: 0 } }, body) },
    { name: "offset-fraction", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0.5" } }, body) },
    { name: "offset-negative", bytes: asarRaw({ "package.json": { size: 4, offset: "-4" } }, body) },
    { name: "size-string", bytes: asarRaw({ "package.json": { size: String(body.byteLength), offset: "0" } }, body) },
    { name: "size-negative", bytes: asarRaw({ "package.json": { size: -1, offset: "0" } }, body) },
    { name: "size-fraction", bytes: asarRaw({ "package.json": { size: 1.5, offset: "0" } }, body) },
    { name: "size-too-long", bytes: asarRaw({ "package.json": { size: body.byteLength + 1, offset: "0" } }, body) },
    { name: "size-zero", bytes: asarRaw({ "package.json": { size: 0, offset: "0" } }, body) },
    { name: "unpacked-zero", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0", unpacked: 0 } }, body) },
    { name: "unpacked-string", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0", unpacked: "yes" } }, body) },
    { name: "unpacked-false", bytes: asarRaw({ "package.json": { size: body.byteLength, offset: "0", unpacked: false } }, body) },
    { name: "files-array", bytes: asarRaw(null, new Uint8Array(0), { table: `{"files":[]}` }) },
    { name: "table-null", bytes: asarRaw(null, new Uint8Array(0), { table: "null" }) },
    { name: "table-bad-json", bytes: asarRaw(null, new Uint8Array(0), { table: "{bad" }) },
    { name: "bom-and-invalid-utf8", bytes: asar({ "package.json": Uint8Array.from([0xef, 0xbb, 0xbf, ...enc("{\"a\":\""), 0xff, 0xfe, ...enc("é\"}")]) }) },
    { name: "unicode-body", bytes: asar({ "package.json": stamped(["linear", "ünïcödé"]) }) },
  ];
  const fromAsar = asarCases.map(({ name, bytes }) => {
    const fs = { "/a": hex(bytes) };
    return { input: { name, path: "/a", fs }, output: packageJsonFromAsar("/a", memRead(fs)) };
  });
  fromAsar.push({ input: { name: "missing-file", path: "/b", fs: { "/a": hex(asar({ "package.json": pkg })) } }, output: packageJsonFromAsar("/b", memRead({ "/a": hex(asar({ "package.json": pkg })) })) });

  const R = "/opt/Lucid/resources";
  const stampedFs: { dir: string; fs: Record<string, string> }[] = [
    { dir: R, fs: { [`${R}/app.asar`]: hex(asar({ "package.json": pkg })) } },
    { dir: R, fs: { [`${R}/app.asar`]: hex(enc("junk")), [`${R}/app/package.json`]: hex(enc(stamped(["linear"]))) } },
    { dir: R, fs: { [`${R}/app/package.json`]: hex(enc(stamped(["linear"]))) } },
    { dir: R, fs: {} },
    { dir: R, fs: { [`${R}/app.asar`]: hex(asar({ "package.json": pkg })), [`${R}/app/package.json`]: hex(enc("loose")) } },
    { dir: R, fs: { [`${R}/app/package.json`]: hex(Uint8Array.from([0xef, 0xbb, 0xbf, ...enc("{}")])) } },
    { dir: R, fs: { [`${R}/app/package.json`]: hex(Uint8Array.from([0x7b, 0xc3, 0x28, 0x7d])) } },
    { dir: `${R}/`, fs: { [`${R}//app.asar`]: hex(asar({ "package.json": pkg })) } },
    { dir: "C:\\Program Files\\Lucid\\resources", fs: { "C:\\Program Files\\Lucid\\resources/app/package.json": hex(enc("{\"x\":1}")) } },
    { dir: "/opt/Lücid ü/resources", fs: { "/opt/Lücid ü/resources/app.asar": hex(asar({ "package.json": stamped(["terminal"]) })) } },
    { dir: R, fs: { [`${R}/app/package.json`]: "" } },
  ];
  const stampedOut = stampedFs.map((input) => ({ input, output: stampedPackageJson(input.dir, memRead(input.fs)) }));

  const pkgText = stamped(["github", "linear"]);
  const engine = [
    { env: { [BUILD_CAPABILITIES_ENV]: "terminal,coordinator,github" }, packaged: true, stamped: stamped([]) },
    { env: { [BUILD_CAPABILITIES_ENV]: "terminal,coordinator,github" }, packaged: true, stamped: stamped(["github"]) },
    { env: { [BUILD_CAPABILITIES_ENV]: "linear,github" }, packaged: true, stamped: pkgText },
    { env: { [BUILD_CAPABILITIES_ENV]: "linear" }, packaged: true, stamped: pkgText },
    { env: {}, packaged: true, stamped: pkgText },
    { env: null, packaged: true, stamped: pkgText },
    { env: { [BUILD_CAPABILITIES_ENV]: "github" }, packaged: true, stamped: null },
    { env: { [BUILD_CAPABILITIES_ENV]: "github" }, packaged: true, stamped: "{bad" },
    { env: { [BUILD_CAPABILITIES_ENV]: "terminal" }, packaged: false, stamped: null },
    { env: { [BUILD_CAPABILITIES_ENV]: "terminal" }, packaged: false, stamped: stamped([]) },
    { env: null, packaged: false, stamped: pkgText },
    { env: { [BUILD_CAPABILITIES_ENV]: " github , linear ,github" }, packaged: true, stamped: stamped(["linear", "github", "bogus"]) },
  ].map((input) => ({ input, output: resolveEngineBuildCapabilities(input.env, { packaged: input.packaged, stamped: input.stamped }) }));

  return {
    isBuildCapability: isCap,
    normalizeBuildCapabilities: normalize,
    parseBuildCapabilitiesList: parseList,
    packagedBuildCapabilities: packaged,
    resolveBuildCapabilities: resolve,
    engineBuildCapabilitiesEnv: engineEnv,
    packageJsonFromAsar: fromAsar,
    stampedPackageJson: stampedOut,
    resolveEngineBuildCapabilities: engine,
  };
}
