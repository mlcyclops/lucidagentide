//! Differential check for `qr`: runs the Rust port on every fixture input.
use lucid_relay_client::qr::{self, QrSvgOptions};
use serde_json::{Value, json};

fn u8s(v: &Value) -> Vec<u8> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| x.as_u64().expect("byte") as u8)
        .collect()
}

fn n(v: &Value) -> usize {
    v.as_u64().expect("number") as usize
}

fn err_json<E: std::fmt::Display>(e: E) -> Value {
    json!({ "error": true, "message": e.to_string() })
}

pub fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("fn");
        let inp = &c["input"];
        let want = &c["output"];
        let got = match f {
            "FORMAT_M" => json!(qr::FORMAT_M),
            "gfMultiply" => json!(qr::gf_multiply(
                inp[0].as_u64().unwrap() as u8,
                inp[1].as_u64().unwrap() as u8
            )),
            "rsGenerator" => json!(qr::rs_generator(n(inp))),
            "rsEncode" => json!(qr::rs_encode(&u8s(&inp["data"]), n(&inp["ecLen"]))),
            "encodeQr" => match qr::encode_qr(inp.as_str().unwrap()) {
                Ok(m) => {
                    assert_eq!(m.modules.len(), m.size, "{f} case {i}: row count");
                    let rows: Vec<String> = m
                        .modules
                        .iter()
                        .map(|r| r.iter().map(|&x| if x { '1' } else { '0' }).collect())
                        .collect();
                    json!({ "version": m.version, "size": m.size, "rows": rows })
                }
                Err(e) => err_json(e),
            },
            "qrSvg" => {
                let o = &inp["opts"];
                let opts = QrSvgOptions {
                    margin: n(&o["margin"]),
                    dark: o["dark"].as_str().unwrap().to_string(),
                    light: o["light"].as_str().map(str::to_string),
                };
                match qr::qr_svg(inp["text"].as_str().unwrap(), &opts) {
                    Ok(s) => json!(s),
                    Err(e) => err_json(e),
                }
            }
            other => panic!("qr case {i}: unknown fn {other}"),
        };
        assert_eq!(got, *want, "{f} case {i} (input {inp})");
    }
}
