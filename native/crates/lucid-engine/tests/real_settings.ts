// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// `bun --preload` this before the REAL engine (desktop/dev.ts) that tests/settings_link.rs starts. The engine asks no
// key store of this machine. It notes each settings change it answers in `changes` in its data root, as
// `<pid> <id> <status>`. While `die-after-the-change` lies there, it ends once it has written a change and before the
// sender has its answer.

import { appendFileSync, existsSync, rmSync } from "node:fs";
import { join } from "node:path";
import "../../../../desktop/scripts/settings_no_key_store.ts";
import { SETTINGS_CHANGE_ROUTE } from "../../../../desktop/settings_path.ts";

type Handler = (this: unknown, req: Request, server: unknown) => Response | undefined | Promise<Response | undefined>;
type Serve = (options: { fetch: Handler }) => unknown;

const data = process.env.LUCID_DATA_ROOT!;
// Every option of the engine's server is passed on; only its handler is wrapped, which Bun.serve's overloads cannot say.
const serve = Bun.serve.bind(Bun) as unknown as Serve;
const watched: Serve = (options) => serve({
  ...options,
  async fetch(req, server) {
    const change = new URL(req.url).pathname === SETTINGS_CHANGE_ROUTE ? req.clone() : null;
    const reply = await options.fetch.call(this, req, server);
    if (!change || !reply) return reply;
    const { id } = (await change.json()) as { id: string };
    appendFileSync(join(data, "changes"), `${process.pid} ${id} ${reply.status}\n`);
    const die = join(data, "die-after-the-change");
    if (reply.status === 200 && existsSync(die)) {
      rmSync(die);
      process.kill(process.pid, "SIGKILL");
    }
    return reply;
  },
});
Object.assign(Bun, { serve: watched });
