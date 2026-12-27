// Differential cases for desktop/repo_root.ts. Records: { fn, input, output }.
// join/dirname are injected as node's posix or win32 flavor (input.flavor); the probe answers true for paths in
// `ok`, throws for paths in `throws`, and records each probed path.
import { posix, win32 } from "node:path";
import { KEYSTONE, gateRefusal, repoCandidates, resolveRepo, type RepoResolution } from "../../../../../desktop/repo_root.ts";

type Rec = { fn: string; input: unknown; output: unknown };
type In = { flavor: "posix" | "win32"; sourceDir: string; execPath: string; ok: string[]; throws: string[] };

const P = (sourceDir: string, execPath: string, ok: string[] = [], throws: string[] = []): In => ({ flavor: "posix", sourceDir, execPath, ok, throws });
const W = (sourceDir: string, execPath: string, ok: string[] = [], throws: string[] = []): In => ({ flavor: "win32", sourceDir, execPath, ok, throws });

const CASES: In[] = [
  P("/$bunfs/root/desktop", "/opt/lucid/resources/repo/bin/lucid-engine", ["/opt/lucid/resources/repo/harness/omp/security_extension.ts"]),
  P("/$bunfs/root/desktop", "/opt/lucid/resources/repo/bin/lucid-engine"),
  P("/repo/desktop", "/home/u/.bun/bin/bun", ["/repo/harness/omp/security_extension.ts"]),
  P("/repo/desktop", "/home/u/.bun/bin/bun", ["/repo/harness/omp/security_extension.ts", "/home/u/.bun/harness/omp/security_extension.ts"]),
  P("/$bunfs/root/desktop", "/opt/l/bin/e", ["/opt/l/harness/omp/security_extension.ts"], ["/$bunfs/root/harness/omp/security_extension.ts"]),
  P("/a/desktop", "/b/bin/e", [], ["/a/harness/omp/security_extension.ts", "/b/harness/omp/security_extension.ts"]),
  P("/", "/e", ["/harness/omp/security_extension.ts"]),
  P("/x/y/desktop/", "/z//bin//e", ["/z/harness/omp/security_extension.ts"]),
  P("/ünï/日本/desktop", "/ü/bin/e", ["/ünï/日本/harness/omp/security_extension.ts"]),
  P("/a/b/../desktop", "/c/./bin/e"),
  W("B:\\~BUN\\desktop", "C:\\app\\resources\\repo\\bin\\lucid-engine.exe", ["C:\\app\\resources\\repo\\harness\\omp\\security_extension.ts"]),
  W("B:\\~BUN\\desktop", "C:\\app\\resources\\repo\\bin\\lucid-engine.exe"),
  W("C:\\repo\\desktop", "C:\\Users\\u\\.bun\\bin\\bun.exe", ["C:\\repo\\harness\\omp\\security_extension.ts"]),
  W("C:/repo/desktop", "D:/app/bin/lucid.exe", ["D:\\app\\harness\\omp\\security_extension.ts"]),
  W("B:\\~BUN\\desktop", "C:\\app\\bin\\e.exe", ["C:\\app\\harness\\omp\\security_extension.ts"], ["B:\\~BUN\\harness\\omp\\security_extension.ts"]),
];

export function cases(): unknown {
  const out: Rec[] = [{ fn: "KEYSTONE", input: null, output: [...KEYSTONE] }];
  for (const c of CASES) {
    const flav = c.flavor === "posix" ? posix : win32;
    const input = { sourceDir: c.sourceDir, execPath: c.execPath, join: flav.join, dirname: flav.dirname };
    out.push({ fn: "repoCandidates", input: c, output: repoCandidates(input) });
    const probed: string[] = [];
    const r = resolveRepo(input, (p) => {
      probed.push(p);
      if (c.throws.includes(p)) throw new Error("EPERM");
      return c.ok.includes(p);
    });
    out.push({ fn: "resolveRepo", input: c, output: { resolution: r, probed } });
  }
  const RES: RepoResolution[] = [
    { root: "/r", proven: false, rejected: [] },
    { root: "/r", proven: false, rejected: ["/a/harness/omp/security_extension.ts"] },
    { root: "/r", proven: false, rejected: ["/a/x", "/b/y"] },
    { root: "C:\\r", proven: false, rejected: ["B:\\~BUN\\harness\\omp\\security_extension.ts", "C:\\app\\harness\\omp\\security_extension.ts"] },
    { root: "/r", proven: true, rejected: [] },
    { root: "", proven: false, rejected: ["", ""] },
    { root: "/ü", proven: false, rejected: ["/ünï/日本"] },
    { root: "/r", proven: false, rejected: ["a, b", "c\nd"] },
    { root: "/r", proven: true, rejected: ["/x"] },
    { root: "/r", proven: false, rejected: ["/1", "/2", "/3"] },
  ];
  for (const r of RES) out.push({ fn: "gateRefusal", input: r, output: gateRefusal(r) });
  return out;
}
