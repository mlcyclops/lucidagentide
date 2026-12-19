// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/git-broker/git_shim.ts - P-SANDBOX.17 (ADR-0399): the contained agent's `git`.
//
// Git for Windows cannot start inside the AppContainer (ADR-0397), so git.cmd (first on the contained
// agent's PATH) runs this with the agent's argv. It hands {args, cwd} to the engine's /api/git/exec
// (LUCID_GIT_URL carries the agent's own token) and replays the host git's stdout, stderr and exit code.
// The engine decides what may run (desktop/git_broker.ts); this side only carries bytes. No stdin.
// LH-03 (ADR-0544): the call goes through engineFetch, so a session with a lane channel key MACs it and takes the
// answer only with the engine's proof (an unproven answer is a broker failure, exit 128, never replayed output).

import { engineFetch } from "../../harness/omp/engine_channel.ts";

const url = process.env.LUCID_GIT_URL;
if (!url) {
  process.stderr.write("git: LUCID's git broker is not available in this session (LUCID_GIT_URL is unset)\n");
  process.exit(128);
}
let res: Response;
try {
  // P-OWN.1: `target` names this session (LUCID_INTERJECT_TARGET, inherited from the engine) so the
  // checkout commit gate knows whose edits are whose. It labels; it authorizes nothing.
  res = await engineFetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ args: process.argv.slice(2), cwd: process.cwd(), target: process.env.LUCID_INTERJECT_TARGET ?? "" }) });
} catch (e) {
  process.stderr.write(`git: could not reach LUCID's git broker: ${e instanceof Error ? e.message : String(e)}\n`);
  process.exit(128);
}
const body = (await res.json().catch(() => null)) as { ok?: boolean; data?: { code?: number; stdout?: string; stderr?: string } } | null;
if (!res.ok || !body?.ok || !body.data) {
  process.stderr.write(`git: LUCID's git broker answered ${res.status}\n`);
  process.exit(128);
}
// process.stdout/stderr, not Bun.write(Bun.stdout, ...): Bun.write truncates its target first, and on a pipe that
// fails (EINVAL ftruncate), so every brokered call whose output was piped crashed with exit 1 (ADR-0810 amendment 1).
const replay = (stream: NodeJS.WriteStream, b64: string | undefined): Promise<void> => {
  const bytes = Buffer.from(b64 ?? "", "base64");
  if (!bytes.length) return Promise.resolve();
  const { promise, resolve } = Promise.withResolvers<void>();
  stream.write(bytes, () => resolve());
  return promise;
};
await replay(process.stdout, body.data.stdout);
await replay(process.stderr, body.data.stderr);
process.exit(typeof body.data.code === "number" ? body.data.code : 128);
