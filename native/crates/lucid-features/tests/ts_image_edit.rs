// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid_features::image_edit` beside `desktop/image_edit.ts` and `desktop/ask_lucid_images.ts`, run by bun on the same
//! cases: what is sent byte for byte, what comes back, every refusal, the saved record and the download's containment.
//! The network is a script on both sides. Keys are made up.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use lucid_base::short_folder::ShortFolder;
use lucid_features::image_edit::{
    BodyFail, HttpAnswer, HttpRequest, IMAGE_EDIT_LIMITS, IMAGE_EDIT_MODELS, IMAGE_EDIT_QUALITIES,
    ImageEditDeps, ImageEditFail, ImageEditRequest, ImageModelPick, ImageProvider, SendFail,
    Verdict, available_image_models, edit_image, image_egress_verdict, image_model_options,
    last_gemini_image, pick_image_model, sanitize_provider_message, save_as_source,
    save_edited_image,
};
use lucid_policy::managed_config::{ManagedEgressPolicy, PolicyList};
use serde_json::{Map, Value, json};

const KEY: &str = "made-up-key-0123456789";
const BOUNDARY: &str = "----WebKitFormBoundary000102030405060708090a0b0c0d0e0f";

const SCRIPT: &str = r#"
const m = await import("./desktop/image_edit.ts");
const a = await import("./desktop/ask_lucid_images.ts");
const fs = await import("node:fs/promises");
const { readFileSync, realpathSync, statSync } = await import("node:fs");
const input = await Bun.stdin.json();
const out = {};
const expand = (v) => typeof v === "string" ? v : v == null ? v : (v.prefix ?? "") + v.repeat.repeat(v.times);

out.models = m.IMAGE_EDIT_MODELS;
out.limits = m.IMAGE_EDIT_LIMITS;
out.qualities = m.IMAGE_EDIT_QUALITIES;
out.endpoints = m.IMAGE_EDIT_ENDPOINTS;
out.names = m.IMAGE_PROVIDER_NAME;

const wire = async (url, init) => {
  const r = new Request(url, { ...init, signal: undefined });
  const type = r.headers.get("content-type") ?? "";
  const boundary = type.includes("boundary=") ? type.split("boundary=")[1] : null;
  let body = Buffer.from(await r.arrayBuffer()).toString("latin1");
  const headers = [...r.headers].map(([k, v]) => [k, boundary ? v.replaceAll(boundary, "B") : v]).sort();
  if (boundary) body = body.replaceAll(boundary, "B");
  return { method: r.method, url, headers, body: Buffer.from(body, "latin1").toString("base64") };
};

out.edits = [];
for (const c of input.edits) {
  const sent = [], asked = [];
  let at = 0;
  const fetchFake = async (url, init) => {
    sent.push(await wire(url, init));
    const r = c.responses[at++];
    if (r === "unreachable" || r === undefined) throw new Error("no");
    if (r === "hang") return new Promise(() => {});
    if (init.redirect === "error" && [301, 302, 303, 307, 308].includes(r.status)) throw new TypeError("redirect");
    const body = r.b64 !== undefined ? Buffer.from(r.b64, "base64") : expand(r.body ?? "");
    return new Response(body, { status: r.status, headers: r.contentLength ? { "content-length": String(r.contentLength) } : {} });
  };
  const req = { modelId: c.modelId, prompt: expand(c.prompt), image: { data: expand(c.data), mimeType: c.mimeType }, ...(c.quality === undefined ? {} : { quality: c.quality }) };
  const res = await m.editImage(req, {
    env: c.env,
    fetch: fetchFake,
    egress: async (u) => { asked.push(u); const d = c.deny?.[new URL(u).host]; return d === undefined ? { allow: true } : { allow: false, reason: d }; },
    allowed: (ref) => !(c.forbid ?? []).includes(ref),
    ...(c.timeoutMs ? { timeoutMs: c.timeoutMs } : {}),
  });
  if (res.ok) res.data = Buffer.from(res.data).toString("base64");
  out.edits.push({ name: c.name, result: res, sent, asked });
}

out.sanitized = input.sanitize.map(([raw, key]) => m.sanitizeProviderMessage(raw, key));
out.gemini = input.gemini.map((b) => m.lastGeminiImage(b));
out.picks = input.picks.map(({ env, forbid, saved }) => {
  const available = m.availableImageModels(env, (ref) => !forbid.includes(ref));
  const pick = m.pickImageModel(available, saved);
  return { options: a.imageModelOptions(available), pick: pick.kind === "choice" ? ["choice", pick.model.id] : pick.kind === "ask" ? ["ask", ...pick.options.map((x) => x.id)] : ["none"] };
});
out.egress = input.egress.map((i) => a.imageEgressVerdict(i));

out.saves = [];
for (const s of input.saves) {
  const bytes = new Uint8Array(Buffer.from(s.data, "base64"));
  const res = await m.saveEditedImage({ ok: true, mimeType: s.mimeType, data: bytes, model: "grok-imagine-image-2.0", provider: "xai", sourceSha256: "abc" }, { prompt: s.prompt }, {
    root: input.tsRoot, now: () => s.now, id: () => s.id,
    fs: { mkdir: fs.mkdir, writeFile: fs.writeFile, rm: fs.rm },
  });
  out.saves.push(res.ok ? { ok: true, path: res.path.slice(input.tsRoot.length), record: readFileSync(res.metaPath, "utf8") } : res);
}

out.sources = input.sources.map((requested) => a.saveAsSource(input.imagesDir, requested, { realpath: (p) => realpathSync.native(p), isFile: (p) => statSync(p).isFile() }));

console.log(JSON.stringify(out));
process.exit(0);
"#;

fn repo() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.ancestors()
        .nth(3)
        .expect("three folders up")
        .to_owned()
}

fn bun(input: &Value) -> Value {
    let bun = std::env::var_os("LUCID_TEST_BUN").unwrap_or_else(|| "bun".into());
    let mut child = Command::new(bun)
        .args(["-e", SCRIPT])
        .current_dir(repo())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun runs");
    let mut stdin = child.stdin.take().expect("piped");
    stdin
        .write_all(input.to_string().as_bytes())
        .expect("bun reads");
    drop(stdin);
    let out = child.wait_with_output().expect("bun ends");
    assert!(out.status.success(), "bun failed");
    serde_json::from_slice(&out.stdout).expect("bun writes JSON")
}

fn expand(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => {
            let times = usize::try_from(v["times"].as_u64().expect("times")).expect("fits");
            let mut out = v["prefix"].as_str().unwrap_or_default().to_owned();
            out.push_str(&v["repeat"].as_str().expect("text").repeat(times));
            out
        }
    }
}

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn png() -> String {
    b64(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDRmade up")
}

fn jpeg() -> String {
    b64(&[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3])
}

fn webp() -> String {
    b64(b"RIFF\x04\x00\x00\x00WEBPVP8 ")
}

fn env_of(case: &Value) -> BTreeMap<String, String> {
    case.as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().expect("text").to_owned()))
        .collect()
}

fn list(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().expect("text").to_owned())
        .collect()
}

/// A request as the script reports it, with the boundary written as `B`.
fn wire(request: &HttpRequest) -> Value {
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v.replace(BOUNDARY, "B")))
        .collect();
    headers.sort();
    let mut body = request.body.clone();
    while let Some(at) = body
        .windows(BOUNDARY.len())
        .position(|w| w == BOUNDARY.as_bytes())
    {
        body.splice(at..at + BOUNDARY.len(), *b"B");
    }
    json!({ "method": request.method, "url": request.url, "headers": headers, "body": b64(&body) })
}

fn run_edit(case: &Value) -> Value {
    let env = env_of(&case["env"]);
    let forbid = list(&case["forbid"]);
    let sent = RefCell::new(Vec::new());
    let asked = RefCell::new(Vec::new());
    let responses = case["responses"].as_array().expect("responses");
    let fetch = |request: HttpRequest, max: usize, _: Instant| {
        let at = sent.borrow().len();
        sent.borrow_mut().push(wire(&request));
        let r = match responses.get(at) {
            Some(Value::String(s)) if s == "hang" => return Err(SendFail::TimedOut),
            None | Some(Value::String(_)) => return Err(SendFail::Unreachable),
            Some(r) => r,
        };
        let status = u16::try_from(r["status"].as_u64().expect("status")).expect("fits");
        let body = match r["b64"].as_str() {
            Some(b) => STANDARD.decode(b).expect("base64"),
            None if r["body"].is_null() => Vec::new(),
            None => expand(&r["body"]).into_bytes(),
        };
        let declared = r["contentLength"].as_u64().unwrap_or_default();
        let over = body.len() > max || declared > u64::try_from(max).expect("fits");
        let body = if over {
            Err(BodyFail::TooLarge)
        } else {
            Ok(body)
        };
        Ok(HttpAnswer { status, body })
    };
    let egress = |url: &str| {
        asked.borrow_mut().push(url.to_owned());
        // `new URL(url).host`: the port counts when it is not the scheme's.
        let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
        let host = rest.split('/').next().unwrap_or_default();
        match case["deny"][host].as_str() {
            Some(reason) => Verdict::block(reason),
            None => Verdict {
                allow: true,
                reason: None,
            },
        }
    };
    let data = expand(&case["data"]);
    let prompt = expand(&case["prompt"]);
    let timeout = case["timeoutMs"]
        .as_u64()
        .map_or(IMAGE_EDIT_LIMITS.timeout, Duration::from_millis);
    let result = edit_image(
        &ImageEditRequest {
            model_id: case["modelId"].as_str().expect("a model"),
            prompt: &prompt,
            data: &data,
            mime_type: case["mimeType"].as_str().expect("a type"),
            quality: case["quality"].as_str(),
        },
        &ImageEditDeps {
            env: &|name| env.get(name).cloned(),
            fetch: &fetch,
            egress: &egress,
            allowed: &|model| !forbid.iter().any(|f| f == model),
            timeout,
            boundary: BOUNDARY,
        },
    );
    let result = match result {
        Ok(ok) => json!({
            "ok": true,
            "mimeType": ok.mime_type,
            "data": b64(&ok.data),
            "model": ok.model,
            "provider": ok.provider,
            "sourceSha256": ok.source_sha256,
        }),
        Err(ImageEditFail { error, status }) => {
            let mut out = json!({ "ok": false, "error": error });
            if let Some(status) = status {
                out["status"] = status.into();
            }
            out
        }
    };
    json!({ "name": case["name"], "result": result, "sent": sent.into_inner(), "asked": asked.into_inner() })
}

/// A case of `editImage`: the defaults of an `OpenAI` edit with `change` on top.
fn edit(name: &str, change: &Value) -> Value {
    let mut case = json!({
        "name": name,
        "env": { "OPENAI_API_KEY": format!(" {KEY} "), "GEMINI_API_KEY": KEY, "XAI_API_KEY": KEY },
        "modelId": "gpt-image-2.6-sunburst",
        "prompt": "make the sky red",
        "data": png(),
        "mimeType": "image/png",
        "responses": [{ "status": 200, "body": json!({ "data": [{ "b64_json": png() }] }).to_string() }],
    });
    for (k, v) in change.as_object().expect("an object") {
        case[k] = v.clone();
    }
    case
}

#[expect(clippy::too_many_lines, reason = "a table of cases")]
fn edit_cases() -> Vec<Value> {
    let gemini = "gemini-nano-banana-2.1";
    let grok = "grok-imagine-image-2.0";
    let ok = |body: Value| json!([{ "status": 200, "body": body.to_string() }]);
    let link = |url: &str| json!({ "status": 200, "body": json!({ "data": [{ "url": url }] }).to_string() });
    let image = |b: String| json!({ "status": 200, "b64": b });
    let mut cases = vec![
        edit("openai", &json!({})),
        edit(
            "openai quality and line ends",
            &json!({ "quality": "high", "prompt": "  one\r\ntwo\nthree\rfour \"five\" é 日 \u{2028} ", "data": jpeg(), "mimeType": "image/png" }),
        ),
        edit(
            "openai webp",
            &json!({ "data": webp(), "mimeType": "image/webp", "modelId": "gpt-image-2.6-flare" }),
        ),
        edit(
            "google",
            &json!({ "modelId": gemini, "quality": "high", "prompt": "a \"quoted\" change\n\u{1}\u{7f}\u{2029} é", "responses": ok(json!({ "outputs": [
                { "type": "image", "data": jpeg() },
                { "inline_data": { "data": webp() } },
                { "type": "text", "text": "done" },
            ] })) }),
        ),
        edit(
            "google camel",
            &json!({ "modelId": gemini, "responses": ok(json!({ "a": [[{ "inlineData": { "data": format!("{}\n ", jpeg()) } }]] })) }),
        ),
        edit(
            "google no image",
            &json!({ "modelId": gemini, "responses": ok(json!({ "outputs": [{ "type": "image", "data": "" }] })) }),
        ),
        edit(
            "xai",
            &json!({ "modelId": grok, "data": jpeg(), "mimeType": "image/jpeg", "quality": "low" }),
        ),
        edit(
            "xai link",
            &json!({ "modelId": grok, "responses": [link("https://img.example:8443/a b.png?x=1"), image(png())] }),
        ),
        edit(
            "xai link not https",
            &json!({ "modelId": grok, "responses": [link("http://img.example/a.png")] }),
        ),
        edit(
            "xai link not a url",
            &json!({ "modelId": grok, "responses": [link("not a url")] }),
        ),
        edit(
            "xai link empty",
            &json!({ "modelId": grok, "responses": [link("")] }),
        ),
        edit(
            "xai link denied",
            &json!({ "modelId": grok, "deny": { "img.example:8443": "no such host there. " }, "responses": [link("https://img.example:8443/a.png")] }),
        ),
        edit(
            "xai link redirects",
            &json!({ "modelId": grok, "responses": [link("https://img.example/a.png"), { "status": 302 }] }),
        ),
        edit(
            "xai link missing",
            &json!({ "modelId": grok, "responses": [link("https://img.example/a.png"), { "status": 404, "body": "no" }] }),
        ),
        edit(
            "xai link unreachable",
            &json!({ "modelId": grok, "responses": [link("https://img.example/a.png"), "unreachable"] }),
        ),
        edit(
            "xai link not an image",
            &json!({ "modelId": grok, "responses": [link("https://img.example/a.png"), { "status": 200, "body": "GIF89a" }] }),
        ),
        edit(
            "xai link too large",
            &json!({ "modelId": grok, "responses": [link("https://img.example/a.png"), { "status": 200, "body": "x", "contentLength": 999_999_999 }] }),
        ),
        edit(
            "openai link is not followed",
            &json!({ "responses": [link("https://img.example/a.png")] }),
        ),
        edit("unknown model", &json!({ "modelId": "dall-e" })),
        edit(
            "forbidden",
            &json!({ "forbid": ["openai/gpt-image-2.6-sunburst"] }),
        ),
        edit("no key", &json!({ "env": { "OPENAI_API_KEY": "  " } })),
        edit("no key google", &json!({ "modelId": gemini, "env": {} })),
        edit("no prompt", &json!({ "prompt": " \u{feff}\n " })),
        edit(
            "long prompt",
            &json!({ "prompt": { "repeat": "𝄞", "times": 2001 } }),
        ),
        edit(
            "longest prompt",
            &json!({ "prompt": { "repeat": "𝄞", "times": 2000 } }),
        ),
        edit("bad quality", &json!({ "quality": "best" })),
        edit("bad type", &json!({ "mimeType": "image/gif" })),
        edit("not base64", &json!({ "data": "abc" })),
        edit("not base64 either", &json!({ "data": "ab=c" })),
        edit("three pads", &json!({ "data": "a===" })),
        edit("pads alone", &json!({ "data": "====" })),
        edit("not an image", &json!({ "data": b64(b"GIF89a....") })),
        edit(
            "input too large",
            &json!({ "data": { "repeat": "A", "times": 27_962_040 } }),
        ),
        edit(
            "denied",
            &json!({ "deny": { "api.openai.com": "CUI lockdown is on..." } }),
        ),
        edit(
            "denied without a reason",
            &json!({ "deny": { "api.openai.com": "" } }),
        ),
        edit("unreachable", &json!({ "responses": ["unreachable"] })),
        edit("slow", &json!({ "responses": ["hang"], "timeoutMs": 1 })),
        edit(
            "declared too large",
            &json!({ "responses": [{ "status": 200, "body": "{}", "contentLength": 999_999_999 }] }),
        ),
        edit(
            "not json",
            &json!({ "responses": [{ "status": 200, "body": "<html>" }] }),
        ),
        edit(
            "json after a mark",
            &json!({ "responses": [{ "status": 200, "body": format!("\u{feff}{}", json!({ "data": [{ "b64_json": png() }] })) }] }),
        ),
        edit(
            "null",
            &json!({ "responses": [{ "status": 200, "body": "null" }] }),
        ),
        edit(
            "no image",
            &json!({ "responses": ok(json!({ "data": [] })) }),
        ),
        edit(
            "bad image base64",
            &json!({ "responses": ok(json!({ "data": [{ "b64_json": "***" }] })) }),
        ),
        edit(
            "not an image back",
            &json!({ "responses": ok(json!({ "data": [{ "b64_json": b64(b"text") }] })) }),
        ),
        edit(
            "image too large",
            &json!({ "modelId": gemini, "responses": [{ "status": 200, "body": { "prefix": "{\"type\":\"image\",\"data\":\"", "repeat": "A", "times": 41_943_060 } }] }),
        ),
    ];
    // The body of the last one is closed.
    let last = cases.last_mut().expect("a case");
    let mut body = expand(&last["responses"][0]["body"]);
    body.push_str("\"}");
    last["responses"][0]["body"] = body.into();
    for (status, body) in [
        (401, json!({ "error": { "message": format!("Incorrect API key provided: {KEY}. Use sk-abcdefgh12345 or AIza01234567890123456789 or xai-12345678 with Bearer\u{a0}zz.zz") } }).to_string()),
        (403, json!({ "error": "forbidden\r\n\tfor   you" }).to_string()),
        (429, json!({ "message": "slow down" }).to_string()),
        (400, json!({ "error": { "message": null }, "message": "outer" }).to_string()),
        (400, json!({ "error": { "message": 7 } }).to_string()),
        (500, "<html>oops</html>".to_owned()),
        (503, json!({ "error": { "message": format!("{}𝄞𝄞{}", "a".repeat(195), "b".repeat(20)) } }).to_string()),
    ] {
        cases.push(edit(
            &format!("http {status} {}", cases.len()),
            &json!({ "responses": [{ "status": status, "body": body }] }),
        ));
    }
    cases
}

/// An image block under `levels` objects.
fn nested(levels: usize, data: &str) -> Value {
    (0..levels).fold(
        json!({ "type": "image", "data": data }),
        |inner, _| json!({ "a": inner }),
    )
}

fn pick_cases() -> Vec<Value> {
    let all = json!({ "OPENAI_API_KEY": KEY, "GEMINI_API_KEY": KEY, "XAI_API_KEY": KEY });
    vec![
        json!({ "env": {}, "forbid": [], "saved": null }),
        json!({ "env": all, "forbid": [], "saved": null }),
        json!({ "env": all, "forbid": [], "saved": "grok-imagine-image-2.0" }),
        json!({ "env": all, "forbid": ["openai/gpt-image-2.6-sunburst"], "saved": "gpt-image-2.6-sunburst" }),
        json!({ "env": { "XAI_API_KEY": KEY }, "forbid": [], "saved": "gone" }),
    ]
}

fn egress_cases() -> Vec<Value> {
    let mut cases = Vec::new();
    for host in [
        Value::Null,
        json!("  "),
        json!(" API.OpenAI.com "),
        json!("api.x.ai"),
    ] {
        for (verdict, locked, exempt) in [
            ("allow", false, false),
            ("prompt", false, false),
            ("block", false, false),
            ("allow", true, false),
            ("prompt", true, true),
        ] {
            for managed in [
                Value::Null,
                json!({}),
                json!({ "deniedHosts": ["openai.com"] }),
                json!({ "allowedHosts": ["api.x.ai"] }),
                json!({ "allowedHosts": "nonsense" }),
            ] {
                cases.push(json!({ "host": host, "verdict": verdict, "locked": locked, "exempt": exempt, "managed": managed }));
            }
        }
    }
    cases
}

fn managed_of(v: &Value) -> Option<ManagedEgressPolicy> {
    let list = |m: &Map<String, Value>, key: &str| {
        let value = m
            .get(key)
            .map(|v| lucid_policy::json::Value::parse(&v.to_string()).expect("JSON"));
        PolicyList::from_value(value.as_ref())
    };
    v.as_object().map(|m| ManagedEgressPolicy {
        allowed_hosts: list(m, "allowedHosts"),
        denied_hosts: list(m, "deniedHosts"),
        disable_danger_mode: false,
        lock: false,
    })
}

/// The tree both sides judge, under `home`.
fn lay(home: &Path) -> (PathBuf, Vec<Value>) {
    let images = home.join(".omp").join("ask-lucid").join("images");
    let day = images.join("2027-01-01");
    std::fs::create_dir_all(day.join("dir.png")).expect("made");
    for name in ["a.png", "b.txt", "c.JPEG", "d.webp", ".png", "..hidden.png"] {
        std::fs::write(day.join(name), "x").expect("written");
    }
    std::fs::write(home.join("outside.png"), "x").expect("written");
    let named = |name: &str| json!(day.join(name));
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "the links are added on unix only")
    )]
    let mut sources = vec![
        Value::Null,
        json!(""),
        json!("relative/a.png"),
        json!(format!("  {}  ", day.join("a.png").display())),
        named("a.png"),
        named("b.txt"),
        named("c.JPEG"),
        named("d.webp"),
        named(".png"),
        named("..hidden.png"),
        named("gone.png"),
        named("dir.png"),
        named("a.png/"),
        named("../2027-01-01/./a.png"),
        named("../../../../outside.png"),
        json!(home.join("outside.png")),
        json!(images),
        json!("/etc/hostname.png"),
    ];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(home.join("outside.png"), day.join("out.png")).expect("linked");
        symlink(day.join("a.png"), day.join("in.webp")).expect("linked");
        symlink(day.join("b.txt"), day.join("text.png")).expect("linked");
        symlink(home, day.join("home")).expect("linked");
        sources.extend([
            named("out.png"),
            named("in.webp"),
            named("text.png"),
            named("home/outside.png"),
        ]);
    }
    (images, sources)
}

#[test]
#[expect(clippy::too_many_lines, reason = "one bun run, then each table")]
fn edits_saves_and_downloads_are_as_typescript_does_them() {
    let folder = ShortFolder::new().expect("a temporary folder");
    let base = std::fs::canonicalize(folder.path()).expect("there");
    let (home, ts_root, rust_root) = (base.join("home"), base.join("ts"), base.join("rust"));
    let (images, sources) = lay(&home);
    let edits = edit_cases();
    let saves = vec![
        json!({ "id": "abc-1", "now": 1_798_761_599_999_i64, "prompt": "p é", "mimeType": "image/png", "data": png() }),
        json!({ "id": "abc-1", "now": 1_798_761_599_999_i64, "prompt": "again", "mimeType": "image/png", "data": png() }),
        json!({ "id": "abc_2", "now": 0, "prompt": "", "mimeType": "image/jpeg", "data": jpeg() }),
        json!({ "id": "../up", "now": 0, "prompt": "p", "mimeType": "image/png", "data": png() }),
        json!({ "id": "abc-3", "now": 0, "prompt": "p", "mimeType": "image/jpeg", "data": png() }),
        json!({ "id": "abc-4", "now": 0, "prompt": "p", "mimeType": "image/png", "data": b64(b"text") }),
    ];
    let sanitize = vec![
        json!(["  a\u{0}b\u{2028}c\u{85}d  ", ""]),
        json!(["key abc and abcd", "abc"]),
        json!(["key abcd and abcd", "abcd"]),
        json!([format!("BEARER   {KEY} sk-short sk-long_enough-1"), "x"]),
        json!(["a".repeat(201), ""]),
    ];
    let gemini = vec![
        json!({}),
        json!([{ "type": "image", "data": "a" }, { "type": "image", "data": "b" }]),
        json!({ "type": "image", "data": "a", "inline_data": { "data": "b" }, "z": { "type": "image", "data": "c" } }),
        json!({ "data": { "type": "image", "data": "hidden" } }),
        // One image at the deepest level that is still read, and one below it that is not.
        json!([nested(15, "deep"), nested(16, "too deep")]),
    ];
    let picks = pick_cases();
    let egress = egress_cases();
    let theirs = bun(&json!({
        "edits": edits,
        "sanitize": sanitize,
        "gemini": gemini,
        "picks": picks,
        "egress": egress,
        "saves": saves,
        "tsRoot": ts_root,
        "imagesDir": images,
        "sources": sources,
    }));

    let models = serde_json::to_value(&IMAGE_EDIT_MODELS).expect("serializes");
    let mut expected = theirs["models"].clone();
    for m in expected.as_array_mut().expect("a list") {
        let m = m.as_object_mut().expect("a model");
        let var = m.remove("envVar").expect("its variable");
        m.insert("envVar".to_owned(), var);
    }
    assert_eq!(models, expected);
    let limits = &theirs["limits"];
    assert_eq!(
        [
            IMAGE_EDIT_LIMITS.input_bytes,
            IMAGE_EDIT_LIMITS.output_bytes,
            IMAGE_EDIT_LIMITS.prompt,
            IMAGE_EDIT_LIMITS.response_bytes,
        ]
        .map(|n| json!(n)),
        [
            &limits["inputBytes"],
            &limits["outputBytes"],
            &limits["prompt"],
            &limits["responseBytes"]
        ]
        .map(Value::clone)
    );
    assert_eq!(
        json!(IMAGE_EDIT_LIMITS.timeout.as_millis()),
        limits["timeoutMs"]
    );
    assert_eq!(json!(IMAGE_EDIT_QUALITIES), theirs["qualities"]);
    for provider in [
        ImageProvider::Openai,
        ImageProvider::Google,
        ImageProvider::Xai,
    ] {
        assert_eq!(theirs["endpoints"][provider.as_str()], provider.endpoint());
        assert_eq!(theirs["names"][provider.as_str()], provider.name());
    }

    for (case, theirs) in edits
        .iter()
        .zip(theirs["edits"].as_array().expect("a list"))
    {
        let name = &case["name"];
        let mine = run_edit(case);
        assert!(!mine["result"].to_string().contains(KEY), "{name}");
        assert_eq!(mine["result"], theirs["result"], "{name}");
        assert_eq!(mine["asked"], theirs["asked"], "{name}");
        assert_eq!(mine["sent"], theirs["sent"], "{name}");
    }

    let mine: Vec<String> = sanitize
        .iter()
        .map(|c| {
            sanitize_provider_message(c[0].as_str().expect("text"), c[1].as_str().expect("text"))
        })
        .collect();
    assert_eq!(json!(mine), theirs["sanitized"]);
    let mine: Vec<Option<&str>> = gemini.iter().map(last_gemini_image).collect();
    assert_eq!(json!(mine), theirs["gemini"]);

    let mine: Vec<Value> = picks
        .iter()
        .map(|c| {
            let env = env_of(&c["env"]);
            let forbid = list(&c["forbid"]);
            let available = available_image_models(&|name| env.get(name).cloned(), &|model| {
                !forbid.iter().any(|f| f == model)
            });
            let pick = match pick_image_model(&available, c["saved"].as_str()) {
                ImageModelPick::Choice(m) => vec!["choice", m.id],
                ImageModelPick::Ask(all) => std::iter::once("ask")
                    .chain(all.iter().map(|m| m.id))
                    .collect(),
                _ => vec!["none"],
            };
            json!({ "options": image_model_options(&available), "pick": pick })
        })
        .collect();
    assert_eq!(json!(mine), theirs["picks"]);

    for (c, theirs) in egress
        .iter()
        .zip(theirs["egress"].as_array().expect("a list"))
    {
        let verdict = image_egress_verdict(
            c["host"].as_str(),
            c["verdict"].as_str().expect("text"),
            c["locked"] == true,
            c["exempt"] == true,
            managed_of(&c["managed"]).as_ref(),
        );
        let mut mine = Map::new();
        mine.insert("allow".to_owned(), verdict.allow.into());
        if let Some(reason) = verdict.reason {
            mine.insert("reason".to_owned(), reason.into());
        }
        assert_eq!(&Value::Object(mine), theirs, "{c}");
    }

    for (s, theirs) in saves
        .iter()
        .zip(theirs["saves"].as_array().expect("a list"))
    {
        let data = STANDARD
            .decode(s["data"].as_str().expect("text"))
            .expect("base64");
        let mime_type = s["mimeType"].as_str().expect("text");
        let written = save_edited_image(
            &lucid_features::image_edit::ImageEditOk {
                mime_type: if mime_type == "image/png" {
                    lucid_features::image_edit::ImageMime::Png
                } else {
                    lucid_features::image_edit::ImageMime::Jpeg
                },
                data,
                model: "grok-imagine-image-2.0",
                provider: ImageProvider::Xai,
                source_sha256: "abc".to_owned(),
            },
            s["prompt"].as_str().expect("text"),
            &rust_root,
            s["now"].as_i64().expect("a time"),
            s["id"].as_str().expect("text"),
        );
        let mine = match written {
            Ok(file) => json!({
                "ok": true,
                "path": file.path.to_str().expect("text").strip_prefix(rust_root.to_str().expect("text")),
                "record": std::fs::read_to_string(file.meta_path).expect("written"),
            }),
            Err(error) => json!({ "ok": false, "error": error }),
        };
        assert_eq!(&mine, theirs, "{}", s["id"]);
    }

    for (requested, theirs) in sources
        .iter()
        .zip(theirs["sources"].as_array().expect("a list"))
    {
        let mine = match save_as_source(&images, requested.as_str()) {
            Ok(file) => {
                // The canonical form of Windows; Node leaves its prefix out.
                let path = file.path.to_str().expect("text");
                let path = path.strip_prefix(r"\\?\").unwrap_or(path);
                json!({ "ok": true, "path": path, "name": file.name })
            }
            Err(error) => json!({ "ok": false, "error": error }),
        };
        assert_eq!(&mine, theirs, "{requested}");
    }
}

/// A linked `images` or `ask-lucid` folder would move the containment with it. TypeScript follows it; this does not.
#[cfg(unix)]
#[test]
fn a_linked_images_folder_is_neither_written_through_nor_downloaded_from() {
    use std::os::unix::fs::symlink;
    let folder = ShortFolder::new().expect("a temporary folder");
    let base = std::fs::canonicalize(folder.path()).expect("there");
    let elsewhere = base.join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("images")).expect("made");
    std::fs::write(elsewhere.join("images").join("private.png"), "x").expect("written");
    let png_out = lucid_features::image_edit::ImageEditOk {
        mime_type: lucid_features::image_edit::ImageMime::Png,
        data: STANDARD.decode(png()).expect("base64"),
        model: "grok-imagine-image-2.0",
        provider: ImageProvider::Xai,
        source_sha256: String::new(),
    };
    for (case, link, target) in [
        ("images", "ask-lucid/images", elsewhere.join("images")),
        ("ask-lucid", "ask-lucid", elsewhere.clone()),
    ] {
        let data = base.join(case);
        let link = data.join(link);
        std::fs::create_dir_all(link.parent().expect("a parent")).expect("made");
        symlink(target, &link).expect("linked");
        let images = data.join("ask-lucid").join("images");
        let asked = images.join("private.png");
        assert_eq!(
            save_as_source(&images, asked.to_str()),
            Err("Only images Ask Lucid edited can be saved this way."),
            "{case}"
        );
        assert_eq!(
            save_edited_image(&png_out, "p", &data, 0, "id").map(|_| ()),
            Err("The edited image could not be saved."),
            "{case}"
        );
    }
    let left: Vec<_> = std::fs::read_dir(elsewhere.join("images"))
        .expect("there")
        .collect();
    assert_eq!(left.len(), 1, "nothing was written there");

    // A linked data folder is the user's own arrangement and keeps working.
    let real = base.join("real");
    std::fs::create_dir_all(&real).expect("made");
    let data = base.join("linked-data");
    symlink(&real, &data).expect("linked");
    let saved = save_edited_image(&png_out, "p", &data, 0, "id").expect("saved");
    let images = data.join("ask-lucid").join("images");
    let source = save_as_source(&images, saved.path.to_str()).expect("served");
    assert!(source.path.starts_with(&real), "{:?}", source.path);

    // A linked day folder, and a record that is there already, leave nothing behind.
    let data = base.join("day");
    let first = save_edited_image(&png_out, "p", &data, 0, "first").expect("saved");
    let day = first.path.parent().expect("a day folder").to_owned();
    std::fs::write(day.join("taken.json"), "mine").expect("written");
    assert!(save_edited_image(&png_out, "p", &data, 0, "taken").is_err());
    assert!(!day.join("taken.png").exists());
    assert_eq!(
        std::fs::read_to_string(day.join("taken.json")).expect("kept"),
        "mine"
    );
    std::fs::remove_dir_all(&day).expect("removed");
    symlink(&elsewhere, &day).expect("linked");
    assert!(save_edited_image(&png_out, "p", &data, 0, "second").is_err());
    assert!(!elsewhere.join("second.png").exists());
}
