// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/fixtures/xagent/fake_cli.mjs - P-TERM.2 (ADR-0801): an interactive command-line program standing
// in for an outside agent's plain CLI (claude, gemini, codex) or the `lucid` launcher, run in the Terminal panel by
// tests and the demo. Runs under Bun or Node. Its first argument is the name it stands in for (the shim passes it);
// it prints a banner, one short line each so a terminal never wraps them:
//   fake-<name> ready
//   argv: <every other argument, space separated, or (none)>
//   env: clean | leaked:NAMES
//   data-root: set | unset
// then answers each typed line with `you typed: <line>` until it reads `exit`.
// "env" checks the policy the program runs under. An outside agent's CLI gets an allowlist (ADR-0791), so any
// LUCID_*, OMP_*, PI_*, *_API_KEY, *_TOKEN, *SECRET* or proxy variable is a leak. The `lucid` launcher (Classic hub)
// runs in the user's own terminal (ADR-0800), which keeps the user's own variables and drops only what LUCID adds:
// LUCID_*, OMP_*, PI_*, ASKSAGE_* and provider keys (*_API_KEY). LUCID_DATA_ROOT is set on purpose for the hub.

const [name = "cli", ...args] = process.argv.slice(2);
const LEAK = name === "lucid" ? /^(LUCID_|OMP_|PI_|ASKSAGE_)|_API_KEY$/i : /^(LUCID_|OMP_|PI_)|_API_KEY$|_TOKEN$|SECRET|^HTTPS?_PROXY$/i;
const leaked = Object.keys(process.env).filter((k) => LEAK.test(k) && k.toUpperCase() !== "LUCID_DATA_ROOT").sort();

process.stdout.write(`fake-${name} ready\r\n`);
process.stdout.write(`argv: ${args.length ? args.join(" ") : "(none)"}\r\n`);
process.stdout.write(`env: ${leaked.length ? `leaked:${leaked.join(",")}` : "clean"}\r\n`);
process.stdout.write(`data-root: ${process.env.LUCID_DATA_ROOT ? "set" : "unset"}\r\n`);

let buf = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  buf += chunk;
  let nl;
  while ((nl = buf.search(/\r\n|\r|\n/)) >= 0) {
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + (buf.startsWith("\r\n", nl) ? 2 : 1));
    if (line === "exit") process.exit(0);
    if (line) process.stdout.write(`you typed: ${line}\r\n`);
  }
});
process.stdin.on("end", () => process.exit(0));
process.stdin.resume();
