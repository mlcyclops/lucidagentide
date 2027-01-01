//! Differential check for `drive_file`: runs the Rust port on every fixture input.
//! Replays the scripted fetch replies through `support::Fetch` and compares the recorded requests
//! (boundary scrubbed to `<BOUNDARY>`) and the result with the TS run.
use lucid_relay_client::drive_file::{
    ShareRole, create_relay_file, ensure_relay_file, find_relay_file, read_relay_file,
    share_relay_file, update_relay_file,
};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};
use serde_json::{Value, json};
use std::cell::RefCell;

fn text(v: &Value) -> &str {
    v.as_str()
        .unwrap_or_else(|| panic!("fixture value {v} is not a string"))
}

struct Scripted {
    replies: Vec<Value>,
    calls: RefCell<Vec<HttpRequest>>,
}

impl Fetch for Scripted {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        let i = {
            let mut calls = self.calls.borrow_mut();
            calls.push(req.clone());
            calls.len() - 1
        };
        let r = self
            .replies
            .get(i)
            .cloned()
            .unwrap_or(json!({"status": 500, "body": ""}));
        if let Some(msg) = r.get("reject") {
            return Err(text(msg).to_string());
        }
        Ok(HttpResponse {
            status: r["status"]
                .as_u64()
                .and_then(|s| u16::try_from(s).ok())
                .expect("fixture reply status is an HTTP status code (fits u16)"),
            headers: vec![],
            body: text(&r["body"]).to_string(),
        })
    }
}

fn record(req: &HttpRequest) -> Value {
    let ct = req
        .headers
        .iter()
        .find(|(k, _)| k == "content-type")
        .map_or("", |(_, v)| v.as_str());
    let boundary = ct.find("boundary=lucidrelay").map(|i| {
        let rest = &ct[i + "boundary=".len()..];
        let end = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        rest[..end].to_string()
    });
    let scrub = |s: &str| match &boundary {
        Some(b) => s.replace(b.as_str(), "<BOUNDARY>"),
        None => s.to_string(),
    };
    let mut headers: Vec<(String, String)> = req
        .headers
        .iter()
        .map(|(k, v)| (k.to_lowercase(), scrub(v)))
        .collect();
    headers.sort();
    json!({
        "method": req.method,
        "url": req.url,
        "headers": headers.into_iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
        "body": req.body.as_deref().map(scrub),
    })
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = text(&c["fn"]);
        let input = &c["input"];
        let s = |k: &str| text(&input[k]);
        let mock = Scripted {
            replies: c["replies"]
                .as_array()
                .unwrap_or_else(|| panic!("case {i}: replies is not an array"))
                .clone(),
            calls: RefCell::new(vec![]),
        };
        let res: Result<Value, String> = match f {
            "findRelayFile" => find_relay_file(s("token"), s("name"), &mock)
                .map(|v| json!(v))
                .map_err(|e| e.to_string()),
            "createRelayFile" => create_relay_file(s("token"), s("name"), s("content"), &mock)
                .map(|v| json!(v))
                .map_err(|e| e.to_string()),
            "readRelayFile" => read_relay_file(s("token"), s("fileId"), &mock)
                .map(|v| json!(v))
                .map_err(|e| e.to_string()),
            "updateRelayFile" => update_relay_file(s("token"), s("fileId"), s("content"), &mock)
                .map(|()| Value::Null)
                .map_err(|e| e.to_string()),
            "shareRelayFile" => {
                let role = if s("role") == "reader" {
                    ShareRole::Reader
                } else {
                    ShareRole::Writer
                };
                share_relay_file(s("token"), s("fileId"), s("email"), &mock, role)
                    .map(|()| Value::Null)
                    .map_err(|e| e.to_string())
            }
            "ensureRelayFile" => ensure_relay_file(s("token"), s("name"), s("content"), &mock)
                .map(|v| json!(v))
                .map_err(|e| e.to_string()),
            other => panic!("case {i}: unknown fn {other}"),
        };
        let got = match res {
            Ok(v) => json!({ "ok": v }),
            Err(m) => json!({ "error": true, "message": m }),
        };
        assert_eq!(got, c["output"], "drive_file {f} case {i}: output");
        let recorded: Vec<Value> = mock.calls.borrow().iter().map(record).collect();
        assert_eq!(
            Value::Array(recorded),
            c["requests"],
            "drive_file {f} case {i}: requests"
        );
    }
}
