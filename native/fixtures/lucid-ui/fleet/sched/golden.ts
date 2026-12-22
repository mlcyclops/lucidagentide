// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Goldens for the Rust port of desktop/cron.ts. Run from the repo root:
//   TZ=UTC bun ./native/fixtures/lucid-ui/fleet/sched/golden.ts > native/fixtures/lucid-ui/fleet/sched/cron_utc.json
//   TZ=America/New_York bun ./native/fixtures/lucid-ui/fleet/sched/golden.ts > native/fixtures/lucid-ui/fleet/sched/cron_new_york.json
import { describeCron, firesBetween, nextFire, parseCron } from "../../../../../desktop/cron.ts";

const exprs = ["0 2 * * *", "30 18 * * 1-5", "0 9 * * 0,6", "15 7 * * 1,3", "0 * * * *", "15 * * * *", "*/15 9-17 * * 1-5",
  "0 12 13 * 5", "0 9 31 * *", "0 9 29 2 *", "0 9 30 2 *", "30 2 * * *", "30 1 * * *", "@daily", "@hourly", "@weekly",
  "0 0 * * 7", "1/2/3 * * * *", "*/7 */5 * * *", "5 4 1,15 */2 *", " 0  2 * * * ", "nope", "", "60 * * * *", "0 0 * * 8",
  "*/0 * * * *", "5-1 * * * *", "0 0 * * mon", "0 0 L * *", "0 0 * * 1-"];
const afters = [Date.UTC(2026, 9, 8, 13, 0), Date.UTC(2026, 2, 7, 12, 0), Date.UTC(2026, 9, 31, 12, 0), Date.UTC(2026, 1, 28, 23, 59, 30)];
const out = {
  tz: process.env.TZ,
  describe: exprs.map((e) => [e, describeCron(e)]),
  valid: exprs.map((e) => [e, parseCron(e) !== null]),
  next: exprs.flatMap((e) => afters.map((a) => [e, a, nextFire(e, new Date(a))?.getTime() ?? null])),
  between: ["0 * * * *", "30 2 * * *", "30 1 * * *", "*/30 1-3 * * *"].flatMap((e) => afters.map((a) => [e, a, firesBetween(e, new Date(a), new Date(a + 4 * 86_400_000), 200).map((d) => d.getTime())])),
};
console.log(JSON.stringify(out));
