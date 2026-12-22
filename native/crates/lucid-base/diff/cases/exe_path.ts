// Differential cases for desktop/exe_path.ts. Records: { fn, input, output }.
// The injected isExec is a membership test over `exists`; the probe order is recorded too.
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  absoluteProgram,
  envValue,
  findOnPath,
  isExecutable,
  isFullyQualified,
  pathEnvFrom,
  powershellExe,
  programPath,
  requireProgram,
  system32Exe,
  systemShell,
  systemTool,
} from "../../../../../desktop/exe_path.ts";

type Rec = { fn: string; input: unknown; output: unknown };
type Env = Record<string, string>;

const FQ: [string, string][] = [
  ["C:\\tools", "win32"], ["C:/tools", "win32"], ["c:\\", "win32"], ["C:", "win32"], ["C:tools", "win32"],
  ["\\tools", "win32"], ["/tools", "win32"], ["\\\\srv\\share", "win32"], ["//srv/share", "win32"], ["\\\\\\x", "win32"],
  ["\\\\", "win32"], ["1:\\x", "win32"], ["é:\\x", "win32"], ["", "win32"],
  ["/usr/bin", "linux"], ["usr/bin", "linux"], ["", "linux"], ["C:\\x", "linux"], ["//x", "darwin"], [" /x", "linux"],
];

const ENV_VALUE: [Env, string][] = [
  [{ PATH: "/a" }, "PATH"], [{ Path: "C:\\a" }, "PATH"], [{ path: "x" }, "Path"], [{}, "PATH"],
  [{ PATHEXT: ".EXE" }, "pathext"], [{ SystemRoot: "" }, "SYSTEMROOT"], [{ "ÜNÏ": "u" }, "ünï"],
  [{ A: "1", B: "2" }, "b"], [{ PATH_X: "1" }, "PATH"], [{ " PATH": "1" }, "PATH"],
];

const PATH_ENV_FROM: [Env, string][] = [
  [{ PATH: "/usr/bin:/bin" }, "linux"], [{ Path: "C:\\a;C:\\b", PATHEXT: ".EXE;.CMD" }, "win32"], [{}, "win32"],
  [{}, "linux"], [{ PATH: "" , PathExt: "" }, "win32"], [{ path: "x" }, "darwin"], [{ PATHEXT: ".BAT" }, "linux"],
  [{ PATH: "日本:/ü" }, "linux"], [{ PATH: " ; " }, "win32"], [{ Pathext: ".X" }, "win32"],
];

type PE = { platform: string; path: string; pathExt: string | null };
const pe = (platform: string, path: string, pathExt: string | null = null): PE => ({ platform, path, pathExt });
const FIND: [string, PE, string[]][] = [
  ["gh", pe("win32", "bin;\"C:\\tools\"", ".EXE;.CMD"), ["C:\\tools\\gh.cmd"]],
  ["gh", pe("linux", "::./bin:/usr/bin"), ["/usr/bin/gh"]],
  ["gh", pe("linux", "::./bin"), ["./bin/gh", "gh"]],
  ["gh", pe("win32", "\\tools;C:tools;/tools;\\\\srv\\share\\bin;D:/bin", ".EXE"), []],
  ["blender.exe", pe("win32", "C:\\B", ".EXE;.CMD"), ["C:\\B\\blender.exe"]],
  ["BLENDER.EXE", pe("win32", "C:\\B", ".exe"), ["C:\\B\\BLENDER.EXE"]],
  ["app.js", pe("win32", "C:\\B", ".EXE"), ["C:\\B\\app.js.exe"]],
  ["bin\\gh", pe("win32", "C:\\B", ".EXE"), ["C:\\B\\bin\\gh.exe"]],
  ["./gh", pe("linux", "/usr/bin"), ["/usr/bin/gh"]],
  ["", pe("linux", "/usr/bin"), ["/usr/bin/"]],
  ["gh", pe("win32", "C:\\a", null), []],
  ["gh", pe("win32", "C:\\a", ""), []],
  ["gh", pe("win32", "C:\\a", " .Exe ; cmd ;;.BAT"), ["C:\\a\\gh.bat"]],
  ["gh", pe("win32", " C:\\a\\..\\b\\ ; \"D:\\x y\" ", ".EXE"), ["D:\\x y\\gh.exe"]],
  ["gh", pe("linux", "/a//b/../c/:/d/"), ["/d/gh"]],
  ["gh", pe("linux", " /usr/bin "), ["/usr/bin/gh"]],
  ["gh", pe("linux", "\"/q\""), ["/q/gh"]],
  ["ünï", pe("linux", "/日本"), ["/日本/ünï"]],
  ["gh", pe("darwin", "/opt/homebrew/bin:/usr/bin"), ["/usr/bin/gh", "/opt/homebrew/bin/gh"]],
  ["gh", pe("win32", "C:\\a;C:\\a", ".EXE"), []],
  ["gh.cmd", pe("win32", "C:\\a", ".EXE"), ["C:\\a\\gh.cmd.exe"]],
];

const SHELL: [string | null, string | null][] = [
  ["D:\\x\\cmd.exe", "C:\\Windows"], ["cmd.exe", "C:\\Windows"], ["C:\\evil\\pwn.exe", "C:\\Windows"], [null, "Windows"],
  ["D:\\x\\CMD.EXE", null], ["D:/x/cmd.exe", null], [null, null], ["", "C:\\Windows"], [null, "C:/W/"], ["\\x\\cmd.exe", "\\\\srv\\w"],
  ["C:\\x\\cmd.exe\\", null],
];

const SYS32: [string, Env][] = [
  ["taskkill.exe", { SystemRoot: "D:\\Win" }], ["taskkill.exe", { SystemRoot: "Win" }], ["cmd.exe", {}],
  ["reg.exe", { SYSTEMROOT: "E:\\W" }], ["x.exe", { SystemRoot: "D:/Win/" }], ["x.exe", { SystemRoot: "" }],
  ["..\\x.exe", { SystemRoot: "C:\\W" }], ["sub/x.exe", { SystemRoot: "\\\\srv\\w" }], ["ünï.exe", {}], ["", { SystemRoot: "C:\\W" }],
];

const PWSH: Env[] = [{ SystemRoot: "C:\\Windows" }, { SystemRoot: "." }, {}, { systemroot: "D:\\W" }, { SystemRoot: "\\W" }, { SystemRoot: "D:\\W\\..\\X" }, { SystemRoot: "D:" }, { SystemRoot: "D:/" }, { SystemRoot: "\\\\s\\h" }, { SystemRoot: " C:\\W" }];

type ProgCase = [string, Env, string, string[]];
const PROGRAM: ProgCase[] = [
  ["gh", { PATH: "/usr/bin" }, "linux", ["/usr/bin/gh"]],
  ["gh", { PATH: "" }, "linux", []],
  ["gh", { Path: "C:\\a;C:\\b", PATHEXT: ".EXE" }, "win32", ["C:\\b\\gh.exe"]],
  ["gh", {}, "win32", ["C:\\a\\gh.exe"]],
  ["gh", { PATH: ".;bin" }, "win32", ["bin\\gh.exe"]],
  ["blender", { PATH: "/opt/b" }, "linux", ["/opt/b/blender"]],
  ["/opt/blender/blender", { PATH: "" }, "linux", []],
  ["C:\\B\\blender.exe", { PATH: "" }, "win32", []],
  ["\\B\\blender.exe", { PATH: "C:\\B" }, "win32", ["C:\\B\\blender.exe"]],
  ["bin/blender", { PATH: "/opt/b" }, "linux", ["/opt/b/bin/blender"]],
  ["tar", { SystemRoot: "C:\\Windows" }, "win32", []],
  ["tar", { PATH: "/bin" }, "linux", ["/bin/tar"]],
  ["tar", { PATH: "" }, "linux", []],
  ["nvidia-smi", { PATH: "/usr/bin" }, "darwin", []],
  ["ünï", { PATH: "/日本" }, "linux", ["/日本/ünï"]],
];

function probe(exists: string[]) {
  const probed: string[] = [];
  const isExec = (p: string, platform: string) => { probed.push(`${platform}|${p}`); return exists.includes(p); };
  return { probed, isExec };
}

function res(f: () => string): unknown {
  try { return { ok: f() }; } catch (e) { return { err: (e as Error).message }; }
}

export function cases(): unknown {
  const out: Rec[] = [];
  for (const [p, plat] of FQ) out.push({ fn: "isFullyQualified", input: [p, plat], output: isFullyQualified(p, plat) });
  for (const [env, name] of ENV_VALUE) out.push({ fn: "envValue", input: [env, name], output: envValue(env, name) ?? null });
  for (const [env, plat] of PATH_ENV_FROM) {
    const r = pathEnvFrom(env, plat);
    out.push({ fn: "pathEnvFrom", input: [env, plat], output: { platform: r.platform, path: r.path, pathExt: r.pathExt ?? null } });
  }
  for (const [bin, env, exists] of FIND) {
    const { probed, isExec } = probe(exists);
    const result = findOnPath(bin, { platform: env.platform, path: env.path, pathExt: env.pathExt ?? undefined }, isExec);
    out.push({ fn: "findOnPath", input: { bin, env, exists }, output: { result, probed } });
  }
  for (const [c, r] of SHELL) out.push({ fn: "systemShell", input: [c, r], output: systemShell(c ?? undefined, r ?? undefined) });
  for (const [n, env] of SYS32) out.push({ fn: "system32Exe", input: [n, env], output: system32Exe(n, env) });
  for (const env of PWSH) out.push({ fn: "powershellExe", input: env, output: powershellExe(env) });
  for (const [bin, env, plat, exists] of PROGRAM) {
    const input = { bin, env, platform: plat, exists };
    let p = probe(exists);
    out.push({ fn: "programPath", input, output: { result: programPath(bin, env, plat, p.isExec), probed: p.probed } });
    p = probe(exists);
    out.push({ fn: "requireProgram", input, output: { result: res(() => requireProgram(bin, env, plat, p.isExec)), probed: p.probed } });
    p = probe(exists);
    out.push({ fn: "absoluteProgram", input, output: { result: res(() => absoluteProgram(bin, env, plat, p.isExec)), probed: p.probed } });
    p = probe(exists);
    out.push({ fn: "systemTool", input, output: { result: res(() => systemTool(bin, env, plat, p.isExec)), probed: p.probed } });
  }
  // isExecutable against a scratch folder: entries are created with the given mode; output is relative-free.
  if (process.platform !== "win32") {
    const dir = mkdtempSync(join(tmpdir(), "lucid-diff-exe-"));
    try {
      const entries: [string, string, number | null][] = [
        ["x755", "file", 0o755], ["x644", "file", 0o644], ["x100", "file", 0o100], ["x010", "file", 0o010],
        ["x001", "file", 0o001], ["x000", "file", 0o000], ["sub", "dir", 0o755], ["missing", "none", null],
      ];
      for (const [name, kind, mode] of entries) {
        const p = join(dir, name);
        if (kind === "file") { writeFileSync(p, "x"); chmodSync(p, mode!); }
        if (kind === "dir") mkdirSync(p);
        for (const plat of ["linux", "win32"]) {
          out.push({ fn: "isExecutable", input: { name, kind, mode, platform: plat }, output: isExecutable(p, plat) });
        }
      }
    } finally { rmSync(dir, { recursive: true, force: true }); }
  }
  return out;
}
