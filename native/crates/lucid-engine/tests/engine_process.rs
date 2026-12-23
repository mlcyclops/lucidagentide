// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The program itself, with an engine it starts: a stand-in run by bun.

mod common;

use std::net::{Ipv4Addr, SocketAddr};
use std::process::Stdio;
use std::sync::Arc;

use common::{Conn, soon};
use serde_json::Value;
use tokio::io::AsyncReadExt as _;
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

const ENGINE: &str = r#"
const server = Bun.serve({ port: Number(process.env.PORT), hostname: "127.0.0.1", fetch(req) {
  const path = new URL(req.url).pathname;
  if (path === "/die") process.exit(7);
  return Response.json({ env: process.env, pid: process.pid, port: server.port });
} });
console.log("some other line");
console.log(`[engine] listening on private port ${server.port}, given out as ${process.env.LUCID_PUBLIC_PORT}`);
"#;

struct Program {
    child: Child,
    addr: SocketAddr,
    log: Arc<Mutex<Vec<u8>>>,
}

impl Program {
    async fn start(engine: &[&str]) -> Self {
        // Free a moment ago; nothing else on this machine is handed the same one that soon.
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("binds");
        let addr = free.local_addr().expect("bound");
        drop(free);
        let mut child = Command::new(env!("CARGO_BIN_EXE_lucid-engine"))
            .args(["--port", &addr.port().to_string(), "--"])
            .args(engine)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("starts");
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut stderr = child.stderr.take().expect("piped");
        let sink = Arc::clone(&log);
        tokio::spawn(async move {
            let mut buf = Vec::new();
            while matches!(stderr.read_buf(&mut buf).await, Ok(n) if n > 0) {
                sink.lock().await.append(&mut buf);
            }
        });
        Self { child, addr, log }
    }

    async fn ask(&self, target: &str) -> (u16, Value) {
        let mut client = soon("the front door", async {
            loop {
                if let Ok(stream) = tokio::net::TcpStream::connect(self.addr).await {
                    return Conn::new(stream);
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        let (code, _, body) = client
            .ask(format!(
                "POST {target} HTTP/1.1\r\nHost: {}\r\nx-lucid-token: SECRET-header\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n\"SECRET-body\"",
                self.addr
            ))
            .await;
        (code, serde_json::from_slice(&body).expect("JSON"))
    }

    /// Asks until the engine answers; gives the errors on the way too.
    async fn until_up(&self) -> (Value, Vec<String>) {
        let mut errors = Vec::new();
        let body = soon("the engine", async {
            loop {
                let (code, body) = self.ask("/env?t=SECRET-query").await;
                if code == 200 {
                    return body;
                }
                assert_eq!(code, 503, "{body}");
                errors.push(body["error"].as_str().expect("text").to_owned());
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await;
        (body, errors)
    }
}

#[tokio::test]
async fn it_starts_the_engine_and_starts_it_again_when_it_ends() {
    let mut program = Program::start(&["bun", "-e", ENGINE]).await;
    let public = program.addr.port().to_string();
    let (first, errors) = program.until_up().await;
    assert!(
        errors.iter().all(|e| e.contains("it is starting")),
        "{errors:?}"
    );
    let env = &first["env"];
    assert_eq!(env["PORT"], "0", "a port of the engine's choice");
    assert_eq!(
        env["LUCID_PUBLIC_PORT"],
        public.as_str(),
        "the port clients know"
    );
    assert_eq!(
        env["LUCID_MAIN_PID"],
        program.child.id().expect("runs").to_string(),
        "the engine ends with the front door"
    );
    assert_ne!(first["port"].to_string(), public, "a private port");

    // The request that ends the engine is not repeated: the next engine would end as well.
    let (code, body) = program.ask("/die?t=SECRET-query").await;
    assert_eq!(
        (code, &body["code"]),
        (502, &Value::from("engine_no_answer"))
    );
    let (second, errors) = program.until_up().await;
    assert_ne!(second["pid"], first["pid"], "a new engine");
    assert!(
        errors
            .iter()
            .any(|e| e.contains("it ended with") && e.contains('7')),
        "the error names the reason: {errors:?}"
    );

    // An orderly end takes the engine along.
    #[cfg(unix)]
    {
        let private = second["port"].as_u64().and_then(|p| u16::try_from(p).ok());
        let private = SocketAddr::from((Ipv4Addr::LOCALHOST, private.expect("a port")));
        let pid = program.child.id().expect("runs").to_string();
        let asked = Command::new("kill").args(["-TERM", &pid]).status().await;
        assert!(asked.expect("kill runs").success(), "it was asked to end");
        let status = soon("the end", program.child.wait()).await.expect("ends");
        assert!(status.success(), "{status}");
        assert!(
            tokio::net::TcpStream::connect(private).await.is_err(),
            "the engine is gone when the front door is"
        );
    }
    let _ = program.child.kill().await;

    let log = String::from_utf8(program.log.lock().await.clone()).expect("UTF-8");
    assert!(log.contains("POST /die: "), "{log}");
    assert!(!log.contains("SECRET"), "{log}");
}

#[tokio::test]
async fn an_engine_that_cannot_start_is_named_as_the_reason() {
    let program = Program::start(&["lucid-no-such-program"]).await;
    let (code, body) = soon("the reason", async {
        loop {
            let (code, body) = program.ask("/").await;
            if !body["error"]
                .as_str()
                .is_some_and(|e| e.contains("starting") || e.contains("not started yet"))
            {
                return (code, body);
            }
        }
    })
    .await;
    assert_eq!(code, 503, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|e| e.contains("it could not be started")),
        "{body}"
    );
}

#[tokio::test]
async fn a_taken_port_and_a_bad_table_stop_the_start() {
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("binds");
    let port = taken.local_addr().expect("bound").port().to_string();
    let run = async |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_lucid-engine"))
            .args(args)
            .output()
            .await
            .expect("runs");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    // The app reads 48 as "the port is taken".
    let (code, _) = run(&["--port", &port, "--engine-port", "1"]).await;
    assert_eq!(code, Some(48), "a taken port");
    let (code, error) = run(&[
        "--port",
        "1",
        "--engine-port",
        "1",
        "--owners",
        "no-such-file",
    ])
    .await;
    assert_eq!(code, Some(1), "{error}");
    assert!(error.contains("the owner table cannot be read"), "{error}");
    for args in [
        &[][..],
        &["--port", "0"],
        &["--port", "5"],
        &["--port", "5", "--"],
        &["--what", "1"],
    ] {
        let (code, error) = run(args).await;
        assert_eq!(code, Some(1), "{args:?}");
        assert!(error.contains("usage:"), "{error}");
    }
}
