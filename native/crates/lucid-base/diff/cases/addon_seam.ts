// Differential cases for desktop/addon_seam.ts. Records: { fn, input, output }.
// One fake add-on root (LUCID_ADDON_DIR) holds every connector below; its path is replaced by "<ADDON>" in every
// output so the fixture carries no temp path. Connectors run through the real `bun` on PATH, as in the TS test.
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { addonDir, connectorStatus, connectorVersion, runConnector, runConnectorReply } from "../../../../../desktop/addon_seam.ts";

type Rec = { fn: string; input: unknown; output: unknown };
/** A connector folder: package.json text and src/cli.ts text (null = file absent). */
type Conn = { packageJson: string | null; cli: string | null };

const PKG = JSON.stringify({ name: "@lucid-addon/x", version: "0.1.0" });
const say = (v: unknown) => `console.log(${JSON.stringify(JSON.stringify(v))});`;
const C = (cli: string | null, packageJson: string | null = PKG): Conn => ({ packageJson, cli });

const CONNECTORS: Record<string, Conn> = {
  ok: C(say({ ok: true, detail: "pushed", url: "https://n8n.local/workflow/7" })),
  okNoDetail: C(say({ ok: true })),
  okFalse: C(say({ ok: false })),
  okTruthy: C(say({ ok: 1, detail: "one" })),
  detailNum: C(say({ ok: true, detail: 5, url: 7, extra: [1, { a: null }] })),
  multi: C(`console.log("log line"); ${say({ ok: true, detail: "last wins" })}`),
  trailingBlank: C(`process.stdout.write(${JSON.stringify(JSON.stringify({ ok: true, detail: "t" }) + "  \n\n")});`),
  garbage: C(`console.log("not json at all");`),
  empty: C(``),
  array: C(`console.log("[1,2]");`),
  nul: C(`console.log("null");`),
  num: C(`console.log("42");`),
  fail: C(`console.error("boom"); process.exit(3);`),
  failJson: C(`${say({ ok: false, detail: "kms refused", pushed: 0 })} process.exit(1);`),
  failJsonOk: C(`${say({ ok: true, detail: "claims ok" })} process.exit(2);`),
  failJsonNoDetail: C(`${say({ ok: true })} process.exit(5);`),
  failSilent: C(`process.exit(4);`),
  failStdout: C(`console.log("only stdout"); process.exit(2);`),
  longErr: C(`console.error("e".repeat(600)); process.exit(1);`),
  longLine: C(`console.log("z".repeat(300));`),
  longDetail: C(say({ ok: true, detail: "d".repeat(600) })),
  unicode: C(say({ ok: true, detail: "ünï 日本 😀", url: "https://例え.jp/ü" })),
  echo: C(`console.log(JSON.stringify({ ok: true, detail: process.argv.slice(2).join(" ") + "|" + process.cwd() }));`),
  slow: C(`await Bun.sleep(10000); ${say({ ok: true })}`),
  noPkg: C(say({ ok: true }), null),
  noCli: C(null),
  verNum: C(say({ ok: true }), JSON.stringify({ version: 1 })),
  verBad: C(say({ ok: true }), "{"),
  verNone: C(say({ ok: true }), "{}"),
  verArr: C(say({ ok: true }), "[]"),
  verNull: C(say({ ok: true }), "null"),
  "../escape": C(say({ ok: true, detail: "outside connectors/" })),
};

const NAMES = [...Object.keys(CONNECTORS), "missing"];
const SLOW_TIMEOUT_MS = 1500;
const TIMEOUT_MS = 30_000;

export async function cases(): Promise<unknown> {
  const out: Rec[] = [];
  const root = mkdtempSync(join(tmpdir(), "lucid-diff-addon-"));
  const prev = process.env.LUCID_ADDON_DIR;
  const rel = (v: unknown): unknown => JSON.parse(JSON.stringify(v ?? null).split(root).join("<ADDON>"));
  try {
    for (const [name, c] of Object.entries(CONNECTORS)) {
      const dir = join(root, "connectors", name);
      mkdirSync(join(dir, "src"), { recursive: true });
      if (c.packageJson !== null) writeFileSync(join(dir, "package.json"), c.packageJson);
      if (c.cli !== null) writeFileSync(join(dir, "src", "cli.ts"), c.cli);
    }
    process.env.LUCID_ADDON_DIR = root;
    out.push({ fn: "addonDir", input: { connectors: CONNECTORS }, output: rel(addonDir()) });
    for (const name of NAMES) {
      const timeoutMs = name === "slow" ? SLOW_TIMEOUT_MS : TIMEOUT_MS;
      const input = { name, verb: "push", artifactFile: "artifact.json", timeoutMs };
      out.push({ fn: "connectorStatus", input, output: rel(connectorStatus(name)) });
      out.push({ fn: "connectorVersion", input, output: rel(connectorVersion(name)) });
      out.push({ fn: "runConnector", input, output: rel(runConnector(name, "push", "artifact.json", timeoutMs)) });
      out.push({ fn: "runConnectorReply", input, output: rel(await runConnectorReply(name, "push", "artifact.json", timeoutMs)) });
    }
  } finally {
    if (prev === undefined) delete process.env.LUCID_ADDON_DIR;
    else process.env.LUCID_ADDON_DIR = prev;
    rmSync(root, { recursive: true, force: true });
  }
  return out;
}
