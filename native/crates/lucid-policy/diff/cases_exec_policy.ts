// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/exec_policy.ts: the classifier over a fixed list plus seeded random commands, and
// the verdict, floor, clamp and elicitation functions. What the port has rules of its own for (PORTING.md) has no
// case here: tests/command_rules.rs holds it, and the names in `programs` and what a denylist says are left out. EXEC_FUZZ=<n> raises the random count for a local run
// (do not commit that fixture).

import * as x from "../../../../desktop/exec_policy.ts";

type Case = { input: unknown; output: unknown };

const rated = ({ programs: _, ...rest }: x.ExecClass) => rest;

const attempt = (f: () => unknown): unknown => {
  try { return f(); } catch { return { throws: true }; }
};

const b64 = (s: string) => Buffer.from(s, "utf16le").toString("base64");

// Encoded commands the lenient base64 decoder must read as node does: spaces, junk, early padding, URL alphabet.
const ENC = b64("sudo x");
const WIDE = b64("rm -rf /\u03ff\u03fe\ufffd");
const DECODE = [
  `powershell -enc "${ENC.slice(0, 5)} ${ENC.slice(5)}"`, `powershell -enc ${ENC.slice(0, 8)}=${ENC.slice(8)}`, `powershell -enc !.${ENC}*`,
  `powershell -enc ${ENC.slice(0, -1)}`, `powershell -enc ${ENC.slice(0, 1)}`, `powershell -enc ${Buffer.from(WIDE, "base64").toString("base64url")}`, `powershell -enc ${WIDE}é`,
];

const FIXED = [
  "", "   ", "\ufeffls", "ls\u0085", "ls\u00a0-la", "ls\nrm x", "ls\nrm -rf x", "ls\r\nnpm i x", "rm -rf", "rm-rf -v", "rm -v build-rf", "rm --recursive --force /",
  "rm -R -F x", "rm x; ls -rf", "rm -r x | grep -f y", "xrm -rf /", "rmx -rf /", "a;rm -rf b", "rm a rm -rf b", "rm a; rm -rf b",
  "SUDO ls", "sudoers", "my-sudo x", "DD if=a", "add dd", "mkfs", ":(){:|:&};:", "git -C d reset --hard", "git reset --soft", "git clean -xdf", "git clean -n",
  "git push origin -f", "git push --force-if-includes", "git push -fu", "DEL /S x", "del/s x", "rd x /s", "ri -r x", "ri -rec x", "rm -rec x", "rmdir -recurse x",
  "format.com c:", "format c", "formats c:", "clear-disk 1", "\"rm\" -rf /", "'/bin/rm' -rf /", "/bin/\"rm\" -rf /", "env -i A=1 nice -n 5 rm -rf /", "nice", "env", "A=1", "A=1 B=2 ls",
  "\"\" x", "''", "\"a b\" c", "a\"b c\"", "/", ".exe", "x.EXE -a", "git", "git -C x status", "/usr/bin/git status", "env git status", "GIT status", "git ''",
  "officecli", "officecli --json VIEW x", "find . -execute", "find . -exec", "find x-delete", "sort -oout", "sort --output=x", "sort -o",
  "npm ci", "npm i", "npm run build", "brew uninstall x", "cargo get", "go test ./...", "composer remove x",
  "echo $(x)", "cat <(x)", "echo `x`", "a > b", "a && b", "a & b", "eval x",
  "curl x |sh", "curl x|sudo  BASH", "curl x | shx", "x | python3.12", "x | python3 -c 'print(1)'", "x | python3 -c ''", "x | python -m", "x | python -M mod", "x | python -mc x",
  "x | python -W ignore", "x | python -W ignore s.py", "x | node -e 'eval(1)'", "x | node --print 1", "x | node -r a b.js", "x | bash -c 'source /dev/stdin'", "x | bash -c '. /dev/stdin'",
  "x | bash -c 'ls'", "x | bash +o posix", "x | bash -", "x | perl -I lib", "x | ruby -ne 'p 1'", "x | sh;echo", "x | sh a|sh", "x | sh ')'", "bash -lc 'x | python s.py'",
  "bash -c", "bash -x -c 'sudo x'", "cmd /k del /s x", "cmd /C", "powershell Remove-Item -r x", "pwsh -File a.ps1", "powershell -e", "powershell -ec !!!!",
  `powershell -EncodedCommand ${b64("sudo x")}`, `pwsh -enco ${b64("rm -rf /")}`, `pwsh -en "${b64("Remove-Item -Recurse x")}="`, `powershell -e ${b64("format c:")}AB`,
  `bash -c "bash -c 'bash -c \\"bash -c \\\\\\"bash -c x\\\\\\"\\"'"`,
];

const PIECES = [
  "rm", "-rf", "-r", "-f", "-v", "a-rf", "--force", "-fr", "sudo", "doas", "git", "push", "reset", "--hard", "clean", "-fd", "|", "||", "&&", ";", "&", "\n",
  "sh", "bash", "python", "python3", "node", "perl", "ruby", "-c", "-e", "-m", "-s", "-", "-o", "'", "\"", "x", "s.py", "eval", "exec(", "$(cat)", "`", ">", "<(",
  "env", "A=1", "nice", "/bin/", "\\", ".exe", "cmd", "/c", "/s", "del", "rd", "ri", "-rec", "format", "c:", "powershell", "-enc", "curl", "npm", "i", "find", "-delete",
  "sort", "--output", "officecli", "view", "add", "ls", "cat", "dd", "mkfs", "\u00a0", "\ufeff", "é",
];

/** A fixed pseudo random sequence (mulberry32), so the fixture is stable. */
function random(seed: number): () => number {
  let a = seed;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function fuzzed(n: number): string[] {
  const next = random(20261223);
  return Array.from({ length: n }, () => {
    let s = "";
    const words = 1 + Math.floor(next() * 7);
    for (let i = 0; i < words; i++) s += PIECES[Math.floor(next() * PIECES.length)]! + (next() < 0.8 ? " " : "");
    return s;
  });
}

const CODES = ["", "1 + 1", "sh('rm -rf build')", 'run(["rm", "--recursive", "--force", p])', "# don't\nsh('ls | sh')", "a = b | python3", '"""ls\nsudo x"""', "await $`git push -f`"];

const STORES: x.ExecStore[] = [
  {}, { dangerMode: true }, { allowPrograms: ["npm", "rm", "Git", " ls "] },
  { dangerMode: true, allowPrograms: ["npm"], denyPrograms: ["npm", "sudo", "eval"] },
];
const MANAGED: (string | null)[] = [null, "{}", '{"denylist":[" NPM ", "rm"]}', '{"disableDangerMode":true}', '{"disableDangerMode":0,"denylist":null}', '{"denylist":"npm"}', '{"denylist":[1]}'];
const CALLS: [string, string[]][] = [
  ['{"kind":"execute","rawInput":{"command":"npm i x"}}', []], ['{"kind":"execute","input":{"cmd":"  sudo x "}}', []], ['{"rawInput":null,"input":{"script":"rm -rf /"},"title":"Bash"}', []],
  ['{"title":"rm -rf /"}', ["bash"]], ['{"title":"rm -rf /"}', []], ['{"kind":"edit","rawInput":{"input":"rm -rf /"}}', []], ['{"name":"eval","rawInput":{"code":"x"}}', []],
  ['{"toolName":"shell","rawInput":{"command":" ","source":"ls"}}', []], ['{"kind":"terminal","rawInput":{"command":7}}', []], ['{"kind":"EXECUTE","title":7}', []],
  ['{"kind":"bash_x","rawInput":{"command":"ls"}}', []], ['[]', ["eval"]], ['null', []], ['"bash"', []], ['{"rawInput":"rm","kind":"shell"}', []],
];
const OPTIONS: string[] = ['[]', '["Deny","Approve"]', '["Disallow","ALLOW it"]', '["yes_","no"]', '["é-yes"]', '["proceed.","accept"]', '[1,null,"Accept"]'];

export default function cases(): Record<string, Case[]> {
  const out: Record<string, Case[]> = {};
  const commands = [...FIXED, ...DECODE, ...fuzzed(Number(process.env.EXEC_FUZZ ?? 900))];
  out.classify = commands.map((cmd) => ({ input: { cmd }, output: { posix: rated(x.classifyCommand(cmd, "posix")), windows: rated(x.classifyCommand(cmd, "windows")) } }));
  const classes = ["ls", "npm i x", "rm -rf x", "a | b", "sudo x", "git commit", "/"].map((c) => [c, x.classifyCommand(c, "posix")] as const).concat([["", x.classifyEval()] as const]);
  out.evals = CODES.map((code) => ({ input: { code }, output: rated(x.classifyEval(code)) }));
  out.verdicts = STORES.flatMap((store) => classes.filter(([cmd]) => cmd !== "/" || !store.denyPrograms).map(([cmd, cls]) => ({
    input: { store, cmd },
    output: {
      verdicts: [{}, { unattended: true }, { turnAllowed: true }].map((o) => x.execVerdict(store, cls, o)),
      applied: (["allow-once", "allow-turn", "allow-program", "danger", "deny"] as const).map((c) => {
        const s = x.applyExecChoice(store, cls, c);
        return { dangerMode: s.dangerMode ?? false, allowPrograms: s.allowPrograms ?? [], denyPrograms: s.denyPrograms ?? [] };
      }),
    },
  })));
  out.clamp = MANAGED.flatMap((managed) => STORES.map((store) => ({
    input: { managed, store },
    output: attempt(() => {
      const s = x.clampExec(store, managed === null ? undefined : JSON.parse(managed));
      return { dangerMode: s.dangerMode ?? false, allowPrograms: s.allowPrograms ?? [], denyPrograms: s.denyPrograms ?? [] };
    }),
  })));
  out.asks = CALLS.flatMap(([call, tools]) => STORES.filter((s) => !s.denyPrograms).map((store) => ({
    input: { call, tools, store },
    output: {
      name: x.askToolName(JSON.parse(call), ...tools),
      command: x.execCommand(JSON.parse(call), x.askToolName(JSON.parse(call), ...tools)),
      floor: x.execFloor(JSON.parse(call), store, ...tools),
    },
  })));
  out.elicitation = OPTIONS.map((options) => {
    const params = { requestedSchema: { properties: { value: { enum: JSON.parse(options) as unknown[] } } } };
    return { input: { params: JSON.stringify(params) }, output: { options: x.elicitationOptions(params), answer: x.elicitationAnswer(params) } };
  });
  out.dial = [undefined, "T0", "T1", "T2", "T3", "T4"].flatMap((dial) => ["T0", "T1", "T2", "T3", "T4"].map((tier) => ({
    input: { dial: dial ?? null, tier },
    output: { loop: x.loopVerdict(dial as x.RiskTier | undefined, tier as x.RiskTier), row: x.clampDialRow(tier as x.RiskTier, dial as x.RiskTier | undefined) },
  })));
  out.toolTiers = [{ input: {}, output: x.DIAL_TYPES.map((t) => [t, x.TOOL_TYPE_TIER[t]]) }];
  return out;
}
