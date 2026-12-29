// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! A held lane's signed calls through the front door. Both ends are the shipped code, run in bun: the lane's
//! `engineFetch` and the engine's `LaneChannels`.

mod common;

use std::net::SocketAddr;
use std::process::Stdio;

use common::{door_to, repo, soon};
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::{Child, Command};

const ENGINE: &str = r#"
const { LaneChannels, answerChannel } = await import(process.env.REPO + "/desktop/lane_channel.ts");
const lanes = new LaneChannels();
// Its own end, for a test program that was killed.
setTimeout(() => process.exit(1), 600_000).unref();
lanes.register("lane-1", process.env.LUCID_LANE_CHANNEL);
const server = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(req) {
  const url = new URL(req.url);
  const lane = await lanes.authenticate(req, url);
  if (!lane) return new Response("forbidden", { status: 403 });
  const sent = Buffer.from(await req.arrayBuffer());
  const status = Number(url.searchParams.get("status") ?? 200);
  return answerChannel(lane, new Response(status === 204 ? null : sent, { status }));
} });
console.log(server.port);
"#;

const LANE: &str = r#"
const { engineFetch } = await import(process.env.REPO + "/harness/omp/engine_channel.ts");
const base = process.env.DOOR;
let n = 0;
for (const target of ["/api/interject/pending?target=lane-1&t=old", "/api/checkin/reply?target=lane-1&q=%20a%2Fb+c&e=", "/api/tool/meta?x=\u00e9|{}"])
  for (const body of [undefined, "{}", '{ "a" : "\u00e9\\n",  "b":1e3 }\n', new Uint8Array(300000).map((_, i) => i)])
    for (const status of [200, 409, 204]) {
      const url = base + target + "&status=" + status;
      const init = body === undefined ? {} : { method: "POST", headers: { "content-type": "application/json" }, body };
      const res = await engineFetch(url, init); // throws when the reply's proof does not hold
      if (res.status !== status) throw new Error(target + ": " + res.status);
      const want = status === 204 || body === undefined ? "" : body;
      if (!Buffer.from(await res.arrayBuffer()).equals(Buffer.from(want))) throw new Error(target + ": another body");
      n++;
    }
console.log(n);
"#;

fn bun(script: &str, door: &str) -> Child {
    Command::new("bun")
        .args(["-e", script])
        .env("REPO", repo())
        .env("DOOR", door)
        .env("LUCID_LANE_CHANNEL", "5a".repeat(32))
        .env_remove("LUCID_ENGINE_ENDPOINT")
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("bun is on PATH")
}

async fn line(child: &mut Child) -> String {
    let mut line = String::new();
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    soon("bun", out.read_line(&mut line)).await.expect("a line");
    line.trim().to_owned()
}

#[tokio::test]
async fn a_signed_request_and_its_signed_reply_hold() {
    common::limit_run();
    let mut engine = bun(ENGINE, "");
    let port: u16 = line(&mut engine).await.parse().expect("a port");
    let door = door_to(SocketAddr::from(([127, 0, 0, 1], port))).await;
    let mut lane = bun(LANE, &format!("http://{}", door.host));
    assert_eq!(
        line(&mut lane).await,
        "36",
        "every call was answered with a valid proof"
    );
}
