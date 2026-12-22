// Differential cases for desktop/system_profile.ts. Output: { <fn>: [{ input, output }] }.
// cpu `times` are [key, value] pairs (key order is data). sampleSystem is async in TS, so its cases are computed
// with top-level await. topProcesses records the argv it ran, with argv[0] "<powershell>" when it equals
// powershellExe() for this process's env (Rust compares against exe_path::powershell_exe with an empty env).
import { powershellExe } from "../../../../../desktop/exe_path.ts";
import {
  aggregateProcs, assessSystem, busyPct, cpuTotals, fmtMB, parseCpuTime, parsePsProcesses, parseUnixProcesses,
  sampleSystem, topProcesses, unixProcName, type ProfileIo, type SystemSnapshot,
} from "../../../../../desktop/system_profile.ts";

type Pairs = [string, number][];
type Cpu = { model: string; speed: number; times: Pairs };
const toCpus = (list: Cpu[]) => list.map((c) => ({ model: c.model, speed: c.speed, times: Object.fromEntries(c.times) }));
const MIB = 1024 * 1024;

/** One sampleSystem run: two cpus() readings (or a throw), mem in bytes. */
type SampleInput = { first: Cpu[] | null; second: Cpu[] | null; totalmem: number; freemem: number };
const SAMPLE_INPUTS: SampleInput[] = [
  { first: [{ model: "Weak CPU", speed: 1600, times: [["user", 100], ["idle", 100]] }], second: [{ model: "Weak CPU", speed: 1600, times: [["user", 200], ["idle", 200]] }], totalmem: 8 * 1024 * MIB, freemem: 1024 * MIB },
  { first: null, second: null, totalmem: 8 * 1024 * MIB, freemem: MIB },
  { first: [{ model: "  Padded Model  ", speed: 3200, times: [["user", 0], ["idle", 0]] }, { model: "x", speed: 1, times: [["user", 0], ["idle", 0]] }], second: [{ model: "", speed: 0, times: [["user", 10], ["idle", 30]] }, { model: "", speed: 0, times: [["user", 10], ["idle", 30]] }], totalmem: 16 * 1024 * MIB + MIB / 2, freemem: MIB / 2 - 1 },
  { first: [], second: [], totalmem: 0, freemem: 0 },
  { first: [{ model: "A", speed: 2000, times: [["user", 50], ["sys", 50], ["idle", 900]] }], second: [{ model: "A", speed: 2000, times: [["user", 50], ["sys", 50], ["idle", 900]] }], totalmem: 1, freemem: 1 },
  { first: [{ model: "A", speed: 2000, times: [["user", 500], ["idle", 500]] }], second: [{ model: "A", speed: 2000, times: [["user", 400], ["idle", 400]] }], totalmem: 3 * MIB, freemem: 2 * MIB },
  { first: [{ model: "ünï 😀", speed: 4800, times: [["user", 0], ["nice", 0], ["sys", 0], ["idle", 0], ["irq", 0]] }], second: [{ model: "z", speed: 1, times: [["user", 1], ["nice", 1], ["sys", 1], ["idle", 5], ["irq", 0]] }], totalmem: 64 * 1024 * MIB, freemem: 32 * 1024 * MIB },
  { first: [{ model: "B", speed: 1000, times: [["user", 0], ["idle", 0]] }], second: [{ model: "B", speed: 1000, times: [["user", 1], ["idle", 7]] }], totalmem: 1.5 * MIB, freemem: 0.5 * MIB },
  { first: [{ model: "C", speed: 1000, times: [["idle", 0]] }], second: [{ model: "C", speed: 1000, times: [["idle", 100]] }], totalmem: 2 * MIB, freemem: 2 * MIB },
  { first: [{ model: "D", speed: 1000, times: [["user", 0]] }], second: [{ model: "D", speed: 1000, times: [["user", 100]] }], totalmem: 2 * MIB, freemem: 2 * MIB },
];
const SAMPLES = await Promise.all(SAMPLE_INPUTS.map(async (input) => {
  let n = 0;
  const io: ProfileIo = {
    cpus: () => { const r = n++ === 0 ? input.first : input.second; if (!r) throw new Error("boom"); return toCpus(r); },
    totalmem: () => input.totalmem, freemem: () => input.freemem, sleep: async () => {},
  };
  return { input, output: await sampleSystem(io, 0) };
}));

const snap = (over: Partial<SystemSnapshot> = {}): SystemSnapshot => ({ cpuModel: "Test CPU", cores: 8, speedMHz: 3200, cpuBusyPct: 20, memTotalMB: 16384, memFreeMB: 8000, ...over });

export function cases(): unknown {
  const totals: Cpu[][] = [
    [], [{ model: "", speed: 0, times: [["user", 10], ["sys", 5], ["idle", 85]] }, { model: "", speed: 0, times: [["user", 20], ["sys", 5], ["idle", 75]] }],
    [{ model: "", speed: 0, times: [] }], [{ model: "", speed: 0, times: [["idle", 100]] }], [{ model: "", speed: 0, times: [["Idle", 100]] }],
    [{ model: "", speed: 0, times: [["user", 0.1], ["nice", 0.2], ["idle", 0.3]] }], [{ model: "", speed: 0, times: [["user", 1e12], ["idle", 1e12]] }],
    [{ model: "", speed: 0, times: [["user", 1], ["nice", 2], ["sys", 3], ["idle", 4], ["irq", 5]] }],
    [{ model: "", speed: 0, times: [["idle ", 7], ["idle", 3]] }], [{ model: "", speed: 0, times: [["user", 3] ] }, { model: "", speed: 0, times: [["idle", 4]] }],
  ];
  const cpuTotalsCases = totals.map((input) => ({ input, output: cpuTotals(toCpus(input)) }));

  const windows: [[number, number], [number, number]][] = [
    [[100, 1000], [190, 1100]], [[0, 0], [50, 100]], [[10, 100], [10, 100]], [[10, 100], [5, 90]], [[0, 0], [0, 100]],
    [[0, 0], [100, 100]], [[50, 100], [40, 200]], [[0, 0], [300, 100]], [[0, 0], [1, 8]], [[0, 0], [1, 200]], [[0, 0], [1, 3]],
    [[0, 0], [2, 3]], [[0.5, 1.5], [1, 2]], [[0, 0], [5, 1000]],
  ];
  const busy = windows.map(([[pb, pt], [nb, nt]]) => ({ input: { prev: { busy: pb, total: pt }, next: { busy: nb, total: nt } }, output: busyPct({ busy: pb, total: pt }, { busy: nb, total: nt }) }));

  const snaps: SystemSnapshot[] = [
    snap(), snap({ cores: 4, cpuBusyPct: 85 }), snap({ cores: 2, memFreeMB: 900 }), snap({ memFreeMB: 1200 }), snap({ cpuBusyPct: 95 }),
    snap({ memFreeMB: 767 }), snap({ cores: 8, speedMHz: 1500, cpuBusyPct: 90 }), snap({ cpuBusyPct: null }),
    { cpuModel: "", cores: 0, speedMHz: 0, cpuBusyPct: null, memTotalMB: 0, memFreeMB: 0 }, snap({ cores: 1, cpuBusyPct: 100, memFreeMB: 100 }),
    snap({ memTotalMB: 65536, memFreeMB: 6000 }), snap({ memTotalMB: 65536, memFreeMB: 6600 }), snap({ memTotalMB: 15365, memFreeMB: 1536 }),
    snap({ memTotalMB: 15365, memFreeMB: 1535 }), snap({ cpuBusyPct: 84 }), snap({ cores: 5, speedMHz: 2000, cpuBusyPct: 86 }),
    snap({ cores: 4, speedMHz: 0, cpuBusyPct: 50, memFreeMB: 100, memTotalMB: 0 }), snap({ cores: 1, cpuBusyPct: 85 }), snap({ cpuBusyPct: 0, memFreeMB: 0 }),
    snap({ speedMHz: 1999, cpuBusyPct: 85, memFreeMB: 10240 }),
  ];
  const assess = snaps.map((input) => ({ input, output: assessSystem(input) }));

  const mbs = [1536, 16384, 900, 0, -5, -0.4, 0.5, 1023.4, 1023.5, 1024, 1025, 1126.4, 10239, 10240, 10752, 5 * 1024 + 51, 1e7, 2047.9, 9.6e3, 123.456];
  const fmt = mbs.map((input) => ({ input, output: fmtMB(input) }));

  const psTexts = [
    JSON.stringify([{ ProcessName: "chrome", Id: 1, CPU: 120.7, WorkingSet64: 500 * MIB }, { ProcessName: "chrome", Id: 2, CPU: 60.2, WorkingSet64: 300 * MIB }, { ProcessName: "Code", Id: 3, WorkingSet64: 900 * MIB }]),
    JSON.stringify({ ProcessName: "one", WorkingSet64: MIB }), "{torn", "", "null", "[]", "42", "\"str\"", "[null, 5, \"x\", []]",
    JSON.stringify([{ ProcessName: "", WorkingSet64: MIB }, { ProcessName: "neg", WorkingSet64: -1 }, { ProcessName: "zero", WorkingSet64: 0 }, { ProcessName: "str", WorkingSet64: "5" }]),
    JSON.stringify([{ ProcessName: "tiny", WorkingSet64: 1 }, { ProcessName: "half", WorkingSet64: MIB / 2, CPU: 0.5 }, { ProcessName: "big", WorkingSet64: 2 ** 40, CPU: 1e6 }]),
    JSON.stringify([{ ProcessName: "negcpu", WorkingSet64: MIB, CPU: -2.5 }, { ProcessName: "negsmall", WorkingSet64: MIB, CPU: -0.4 }, { ProcessName: "cpustr", WorkingSet64: MIB, CPU: "1" }]),
    JSON.stringify([{ ProcessName: "ünï 😀", WorkingSet64: 3 * MIB, CPU: 2.49 }]), `  [{"ProcessName":"ws","WorkingSet64":1048576}]  `,
    JSON.stringify([{ processname: "lower", workingset64: MIB }]),
  ];
  const ps = psTexts.map((input) => ({ input, output: parsePsProcesses(input) }));

  const unixTexts = [
    "RSS TIME COMMAND\n2048000 1:02.50 /usr/bin/node server.js --x\nnot a row\n4096 0:00.00 bash", "",
    ["409600 10:00.00 /Applications/Google Chrome.app/Contents/MacOS/Google Chrome --flag", "204800 01:00:00 /Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Helpers/Google Chrome Helper (Renderer).app/Contents/MacOS/Google Chrome Helper (Renderer) --type=renderer", "102400 2-01:00:00 firefox-esr -P default", "10240 00:00:01 [kworker/0:1]"].join("\n"),
    "1024 0:01 /usr/bin/tool --token=sk-SECRET --out=x.app\n1024 0:01 [kworker --pass=1]\n1024 0:01 /usr/bin/x --cfg=/a/Evil.app/y\n1024 0:01 /usr/bin/tool secretpos foo.app/z",
    "511 0:01 small\n512 0:01 rounds-up\n0 0:01 zero", "  2048   1:00   spaced cmd  \r\n2048\t1:00\ttabbed", "2048 junk cmd", "2048 1:00", "-2048 1:00 neg",
    "1024 0:01 ünï/😀 --x", "1024 1-02:03:04.5 long\n1024 99:59 m", "\n\n\n", "1024 0:01 /a b/c d -e", "1048576 0:00.49 /usr/libexec/x",
  ];
  const unix = unixTexts.map((input) => ({ input, output: parseUnixProcesses(input) }));

  const names = [
    "/usr/bin/node server.js", "node", "", "   ", " leading", "/usr/bin/", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome --flag",
    "/Applications/A.app/Contents/B.app/Contents/MacOS/B", "Applications/A.app/Contents/MacOS/A", "/A.app/Contents/x", "/x/.app/Contents/y",
    "/a/b.APP/Contents/c", "/a/b.app/contents/c", "[kworker/0:1]", "[kworker --pass=1]", "[]", "[a b]", "/usr/bin/x --cfg=/a/Evil.app/y",
    "/usr/bin/tool secretpos foo.app/z", "C:\\bin\\x.exe", "/opt/Ünï Côde.app/Contents/MacOS/Ünï -x", "/a b.app/Contents/x -y", "x\t-y",
    "/usr/bin/a-b -c", "/Applications/Some -dash.app/Contents/MacOS/x",
  ];
  const procName = names.map((input) => ({ input, output: unixProcName(input) }));

  const times = [
    "0:05.40", "12:34", "01:02:03", "3-00:00:00", "abc", "", "5", "1:2", "0:00.50", "0:01.49", "1-1:1", "00:00:00.999", "1:02.", "1:.5",
    "-1:00", "1:-1", "100-23:59:59.99", "1:2:3:4", " 1:00", "1:00 ", "1:60", "٣:٤٥",
  ];
  const cpuTime = times.map((input) => ({ input, output: parseCpuTime(input) }));

  type Row = { name: string; memMB: number; cpuSec: number | null };
  const rowSets: [Row[], number][] = [
    [[{ name: "chrome", memMB: 500, cpuSec: 120 }, { name: "chrome", memMB: 300, cpuSec: 60 }, { name: "Code", memMB: 900, cpuSec: null }], 2],
    [[], 10], [[{ name: "a", memMB: 1, cpuSec: null }], 0],
    [[{ name: "a", memMB: 5, cpuSec: null }, { name: "b", memMB: 5, cpuSec: 1 }, { name: "c", memMB: 5, cpuSec: null }, { name: "a", memMB: 0, cpuSec: 2 }], 10],
    [[{ name: "x", memMB: 1, cpuSec: null }, { name: "x", memMB: 1, cpuSec: null }], 10],
    [[{ name: "x", memMB: 1, cpuSec: 0 }, { name: "x", memMB: 1, cpuSec: null }], 10],
    [Array.from({ length: 15 }, (_, k) => ({ name: `p${k % 12}`, memMB: (k * 37) % 11, cpuSec: k % 3 ? k : null })), 10],
    [[{ name: "Ünï", memMB: 3, cpuSec: 1 }, { name: "ünï", memMB: 3, cpuSec: 1 }], 1],
    [[{ name: "", memMB: 2, cpuSec: 1 }, { name: "z", memMB: 9, cpuSec: 2 }], 5],
    [[{ name: "a", memMB: 1, cpuSec: 1 }, { name: "b", memMB: 2, cpuSec: 2 }, { name: "c", memMB: 3, cpuSec: 3 }], 2],
  ];
  const agg = rowSets.map(([rows, top]) => ({ input: { rows, top }, output: aggregateProcs(rows, top) }));

  const pwsh = powershellExe();
  const execs: { platform: string; out: string | null; top: number }[] = [
    { platform: "win32", out: JSON.stringify([{ ProcessName: "x", WorkingSet64: MIB }]), top: 10 },
    { platform: "linux", out: "1024 0:01 node", top: 10 },
    { platform: "darwin", out: "2048 0:01 /Applications/A.app/Contents/MacOS/A\n1024 0:02 /Applications/A.app/Contents/MacOS/A", top: 10 },
    { platform: "win32", out: null, top: 10 },
    { platform: "linux", out: null, top: 10 },
    { platform: "win32", out: "{torn", top: 10 },
    { platform: "freebsd", out: "1024 0:01 sh", top: 10 },
    { platform: "", out: "", top: 10 },
    { platform: "win32", out: JSON.stringify([{ ProcessName: "a", WorkingSet64: 3 * MIB }, { ProcessName: "b", WorkingSet64: 2 * MIB }]), top: 1 },
    { platform: "linux", out: "3072 0:01 a\n2048 0:01 b\n1024 0:01 c", top: 2 },
  ];
  const top = execs.map((input) => {
    let argv: string[] = [];
    const output = topProcesses(input.platform as NodeJS.Platform, (a) => {
      argv = a;
      if (input.out === null) throw new Error("denied");
      return input.out;
    }, input.top);
    return { input, output: { argv: argv.map((a, k) => (k === 0 && a === pwsh ? "<powershell>" : a)), groups: output } };
  });

  return {
    cpuTotals: cpuTotalsCases,
    busyPct: busy,
    sampleSystem: SAMPLES,
    assessSystem: assess,
    fmtMB: fmt,
    parsePsProcesses: ps,
    parseUnixProcesses: unix,
    unixProcName: procName,
    parseCpuTime: cpuTime,
    aggregateProcs: agg,
    topProcesses: top,
  };
}
