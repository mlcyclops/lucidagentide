// Differential cases for desktop/parent_watch.ts. Hex/octal/binary pid strings are left out: the
// port documents them as a divergence (JS Number() accepts "0x10", the port does not).
import { parentAlive, parentWatchConfig } from "../../../../../desktop/parent_watch.ts";

type Env = Record<string, string>;

function configCases() {
  const rows: [Env, number][] = [
    [{ LUCID_MAIN_PID: "4242" }, 99],
    [{}, 99],
    [{ OTHER: "1" }, 99],
    [{ LUCID_MAIN_PID: "" }, 99],
    [{ LUCID_MAIN_PID: "   " }, 99],
    [{ LUCID_MAIN_PID: "not-a-pid" }, 99],
    [{ LUCID_MAIN_PID: "0" }, 99],
    [{ LUCID_MAIN_PID: "-7" }, 99],
    [{ LUCID_MAIN_PID: "12.5" }, 99],
    [{ LUCID_MAIN_PID: "99" }, 99],
    [{ LUCID_MAIN_PID: "  42  " }, 99],
    [{ LUCID_MAIN_PID: "\t12\n" }, 99],
    [{ LUCID_MAIN_PID: "4242.0" }, 99],
    [{ LUCID_MAIN_PID: "1e3" }, 99],
    [{ LUCID_MAIN_PID: "+7" }, 99],
    [{ LUCID_MAIN_PID: "9007199254740991" }, 99],
    [{ LUCID_MAIN_PID: "9007199254740992" }, 99],
    [{ LUCID_MAIN_PID: "Infinity" }, 99],
    [{ LUCID_MAIN_PID: "42abc" }, 99],
    [{ LUCID_MAIN_PID: "\u0664\u0662" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "250" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "1" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "900000" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "junk" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "0" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "-5" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "0.5" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "100.9" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "1234.99" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "60000" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "60001" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "1e10" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: "Infinity" }, 99],
    [{ LUCID_MAIN_PID: "7", LUCID_PARENT_WATCH_MS: " 300 " }, 99],
    [{ LUCID_MAIN_PID: "1" }, 1],
    [{ LUCID_MAIN_PID: "1" }, 0],
  ];
  return rows.map(([env, selfPid]) => ({
    fn: "parentWatchConfig",
    input: { env, selfPid },
    output: parentWatchConfig(env, selfPid),
  }));
}

/** err: null = the probe returns; { code: string | null } = it throws with that code (null = no code). */
function aliveCases() {
  const rows: [number, { code: string | null } | null][] = [
    [4242, null],
    [4242, { code: "ESRCH" }],
    [4242, { code: "EPERM" }],
    [4242, { code: "EINVAL" }],
    [4242, { code: null }],
    [4242, { code: "" }],
    [4242, { code: "esrch" }],
    [4242, { code: "ESRCH " }],
    [1, { code: "ESRCH" }],
    [1, null],
    [99999, { code: "ENOENT" }],
    [7, { code: "\u00c9SRCH" }],
  ];
  return rows.map(([pid, err]) => ({
    fn: "parentAlive",
    input: { pid, err },
    output: parentAlive(pid, () => {
      if (!err) return;
      throw err.code === null ? new Error("no code at all") : Object.assign(new Error(err.code), { code: err.code });
    }),
  }));
}

export function cases(): unknown {
  return [...configCases(), ...aliveCases()];
}
