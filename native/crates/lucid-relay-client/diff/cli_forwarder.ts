// Differential cases for cli_forwarder: imports the original TS and records inputs plus outputs.
// installCliForwarder runs in a fresh temp dir per case; paths in inputs and outputs use the "<ROOT>"
// placeholder so the Rust side can replay the same scenario in its own temp dir.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FORWARDER_MARKER, forwarderAction, forwarderScript, installCliForwarder } from "../../../../desktop/cli_forwarder.ts";

const TARGETS = [
  "", "C:\\Program Files\\LUCID\\resources\\repo\\bin\\lucid.exe", "/opt/lucid/repo/bin/lucid.exe",
  "C:\\Users\\J\u00fcrgen\\AppData\\lucid.exe", "path with \"quotes\"", "line\r\nbreak", "\u{1F600}", "%PATH%",
  "a\\b/c", "  spaced  ",
];

type Setup = "none" | "file" | "msAsFile" | "cmdAsDir";
type Scenario = { exe: boolean; setup: Setup; existing?: string };

function runScenario(s: Scenario): { outcome: string; content: string | null } {
  const root = mkdtempSync(join(tmpdir(), "lucid-fwd-diff-"));
  try {
    const resourcesPath = join(root, "resources");
    const localAppData = join(root, "local");
    if (s.exe) {
      mkdirSync(join(resourcesPath, "repo", "bin"), { recursive: true });
      writeFileSync(join(resourcesPath, "repo", "bin", "lucid.exe"), "MZ");
    }
    const dir = join(localAppData, "Microsoft", "WindowsApps");
    const file = join(dir, "lucid.cmd");
    if (s.setup === "file") {
      mkdirSync(dir, { recursive: true });
      writeFileSync(file, s.existing!.replaceAll("<ROOT>", root));
    } else if (s.setup === "msAsFile") {
      mkdirSync(localAppData, { recursive: true });
      writeFileSync(join(localAppData, "Microsoft"), "not a dir");
    } else if (s.setup === "cmdAsDir") {
      mkdirSync(file, { recursive: true });
    }
    const outcome = installCliForwarder({ localAppData, resourcesPath });
    let content: string | null = null;
    try { content = readFileSync(file, "utf8").replaceAll(root, "<ROOT>"); } catch { /* absent */ }
    return { outcome, content };
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

export async function cases(): Promise<unknown[]> {
  const out: unknown[] = [{ fn: "FORWARDER_MARKER", input: null, output: FORWARDER_MARKER }];
  for (const t of TARGETS) out.push({ fn: "forwarderScript", input: t, output: forwarderScript(t) });
  const wanted = forwarderScript("C:\\x\\lucid.exe");
  const existings: (string | null)[] = [
    null, "", wanted, wanted + "\r\n", wanted.replaceAll("\r\n", "\n"), "@echo off\r\nrem my own lucid tool\r\n",
    `@echo off\r\n${FORWARDER_MARKER}: old\r\n"C:\\old\\lucid.cmd" %*\r\n`, `@echo off\n${FORWARDER_MARKER}`,
    FORWARDER_MARKER, `${FORWARDER_MARKER}\r\n@echo off`, `@echo off\r\n ${FORWARDER_MARKER}`,
    `@echo off\r\nREM LUCID-CLI-FORWARDER`, `@echo off\r\r\n${FORWARDER_MARKER}`, `@echo off\r\n${FORWARDER_MARKER}\u{1F600}`,
    "@echo off", "\r\n" + FORWARDER_MARKER,
  ];
  for (const existing of existings) out.push({ fn: "forwarderAction", input: { existing, wanted }, output: forwarderAction(existing, wanted) });
  const ours = (target: string) => forwarderScript(target);
  const scenarios: Scenario[] = [
    { exe: false, setup: "none" },
    { exe: false, setup: "file", existing: "@echo off\r\nrem my own lucid tool\r\n" },
    { exe: true, setup: "none" },
    { exe: true, setup: "file", existing: ours("<ROOT>/resources/repo/bin/lucid.exe") },
    { exe: true, setup: "file", existing: "@echo off\r\nrem my own lucid tool\r\n" },
    { exe: true, setup: "file", existing: `@echo off\r\n${FORWARDER_MARKER}: old\r\n"C:\\old\\lucid.cmd" %*\r\n` },
    { exe: true, setup: "file", existing: "" },
    { exe: true, setup: "file", existing: ours("<ROOT>/resources/repo/bin/lucid.exe").replaceAll("\r\n", "\n") },
    { exe: true, setup: "msAsFile" },
    { exe: true, setup: "cmdAsDir" },
    { exe: false, setup: "msAsFile" },
  ];
  for (const s of scenarios) out.push({ fn: "installCliForwarder", input: s, output: runScenario(s) });
  return out;
}
