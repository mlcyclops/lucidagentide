// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Loaded into the engine by the core smoke test (BUN_OPTIONS --preload): writes one line for each
// request the engine is asked, "<epoch ms> <method> <path>". Changes nothing else.

const to = process.env.CORE_SMOKE_ROUTES;
if (to && process.argv.some((a) => /dev\.ts$|lucid-engine/.test(a))) {
  const { appendFileSync } = require("node:fs");
  const serve = Bun.serve;
  Bun.serve = (options) => {
    const answer = options.fetch;
    if (!answer) return serve(options);
    return serve({
      ...options,
      fetch(req, server) {
        appendFileSync(to, `${Date.now()} ${req.method} ${new URL(req.url).pathname}\n`);
        return answer.call(this, req, server);
      },
    });
  };
}
