// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/omp_bin.ts. The injected probe is encoded as `verdicts: { path: true | false |
// "timeout" }` (absent is false), the injected join is node:path posix, and pathBin is always given (null or text).
import { posix } from "node:path";
import { bunProbeVerdict, isOmpSpawnFailure, ompCandidates, ompUnavailableReport, resolveOmpBin, type OmpCandidateInput } from "../../../../desktop/omp_bin.ts";

type In = { envBin: string | null; installed: (string | null)[]; home: string; exeSuffix: string; pathBin: string | null };

const P = "/usr/local/bin/omp";
const BUN = "/home/n/.bun/bin/omp";
const INPUTS: In[] = [
  { envBin: null, installed: [], home: "/home/n", exeSuffix: "", pathBin: P },
  { envBin: "  /opt/omp\u00a0", installed: [], home: "/home/n", exeSuffix: "", pathBin: null },
  { envBin: "\ufeff", installed: [null, "   ", "/b"], home: "/home/n/", exeSuffix: ".exe", pathBin: "" },
  { envBin: "\u0085", installed: ["/opt/omp", "/opt/omp", " /m "], home: "/home/n", exeSuffix: "", pathBin: P },
  { envBin: BUN, installed: [P], home: "/home/n", exeSuffix: "", pathBin: P },
  { envBin: "rel/omp", installed: [], home: "/", exeSuffix: "", pathBin: "/ünï 🦀/omp" },
  { envBin: null, installed: [], home: "", exeSuffix: "", pathBin: null },
];

const VERDICTS: Record<string, boolean | "timeout">[] = [
  {},
  { [BUN]: true },
  { [P]: true },
  { "/opt/omp": "timeout" },
  { "/opt/omp": "timeout", [BUN]: true },
  { [BUN]: "timeout", [P]: "timeout" },
  { "/m": true, "/b": "timeout" },
];

const call = (i: In): OmpCandidateInput => ({ ...i, envBin: i.envBin ?? undefined, join: (...p) => posix.join(...p) });

const MESSAGES = [
  `acp: agent process failed to start: Executable not found in $PATH: "omp"`,
  "AGENT PROCESS FAILED TO START",
  "executable not found in $path",
  "ENOENT: posix_spawn '/home/n/.bun/bin/omp'",
  "ENOENT: posix_spawn '/usr/bin/omp'",
  "ENOENT: posix_spawn '/usr/bin/ompx'",
  "ENOENT: posix_spawn '/usr/bin/omp-x'",
  "ENOENT: posix_spawn '/usr/bin/ompé'",
  "enoent: posix_spawn '/usr/bin/omp'",
  "XENOENT /bin/omp",
  "EPERM_ /bin/omp",
  "éEPERM /bin/omp",
  "EACCES C:\\x\\.BIN\\OMP.EXE",
  "EPERM reading PI-CODING-AGENT/cli.js",
  "EPERM reading \"C:\\\\Users\\\\j\\\\.omp\\\\agent\\\\agent.db\"",
  "ENOENT: open '/tmp/whatever.json'",
  "/bin/omp is missing",
  "",
];

const OUTCOMES = [null, 0, 1, 255].flatMap((exitCode) =>
  [false, true].flatMap((signaled) => [false, true].map((timedOut) => ({ exitCode, signaled, timedOut }))),
);

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const resolutions = INPUTS.flatMap((input) => VERDICTS.map((verdicts) => ({ input, verdicts })));
  const resolve = (c: (typeof resolutions)[number]) => {
    const r = resolveOmpBin(call(c.input), (p) => c.verdicts[p] ?? false);
    return { bin: r.bin, proven: r.proven, indeterminate: r.indeterminate ?? false, rejected: r.rejected, timedOut: r.timedOut };
  };
  return {
    omp_candidates: INPUTS.map((i) => ({ in: i, out: ompCandidates(call(i)) })),
    resolve_omp_bin: resolutions.map((c) => ({ in: c, out: resolve(c) })),
    probe_verdict: OUTCOMES.map((o) => ({
      in: o,
      out: bunProbeVerdict({ exitCode: o.exitCode, signalCode: o.signaled ? "SIGTERM" : null, exitedDueToTimeout: o.timedOut }),
    })),
    is_omp_spawn_failure: MESSAGES.map((m) => ({ in: m, out: isOmpSpawnFailure(m) })),
    omp_unavailable_report: resolutions.slice(0, 8).map((c) => ({
      in: c,
      out: ompUnavailableReport(resolveOmpBin(call(c.input), (p) => c.verdicts[p] ?? false)),
    })),
  };
}
