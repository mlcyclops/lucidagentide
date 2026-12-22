//! Differential check for `preview_snapshot`: runs the Rust port on every fixture input.
//! Numbers may be tagged `{"$num": "NaN"|"Infinity"|"-Infinity"|"-0"}`; equality is bitwise except NaN == NaN.
use lucid_relay_client::preview_snapshot::{
    MAX_SNAPSHOT_EDGE, Rect, fit_within, pen_width_for, to_norm_point,
};
use serde_json::Value;

fn num(v: &Value) -> f64 {
    match v.get("$num").and_then(Value::as_str) {
        Some("NaN") => f64::NAN,
        Some("Infinity") => f64::INFINITY,
        Some("-Infinity") => f64::NEG_INFINITY,
        Some("-0") => -0.0,
        Some(t) => panic!("unknown tag {t}"),
        None => v.as_f64().expect("fixture number is an f64"),
    }
}

fn same(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
}

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let f = c["fn"].as_str().expect("case.fn is a string");
        let inp = &c["input"];
        let out = &c["output"];
        let ctx = format!("preview_snapshot {f} case {i}: input {inp}");
        match f {
            "MAX_SNAPSHOT_EDGE" => assert_eq!(MAX_SNAPSHOT_EDGE, num(out), "{ctx}"),
            "fitWithin" => {
                let s = fit_within(num(&inp[0]), num(&inp[1]), num(&inp[2]));
                assert!(
                    same(s.w, num(&out["w"])) && same(s.h, num(&out["h"])),
                    "{ctx}: got {s:?}, want {out}"
                );
            }
            "toNormPoint" => {
                let r = &inp[2];
                let rect = Rect {
                    left: num(&r["left"]),
                    top: num(&r["top"]),
                    width: num(&r["width"]),
                    height: num(&r["height"]),
                };
                let p = to_norm_point(num(&inp[0]), num(&inp[1]), rect);
                assert!(
                    same(p.x, num(&out["x"])) && same(p.y, num(&out["y"])),
                    "{ctx}: got {p:?}, want {out}"
                );
            }
            "penWidthFor" => {
                let got = pen_width_for(num(inp));
                assert!(same(got, num(out)), "{ctx}: got {got}, want {out}");
            }
            other => panic!("{ctx}: unknown fn {other}"),
        }
    }
}
