// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `lucid_base::json` and `lucid_base::number` against the JavaScript engine itself, run live through `bun` on a
//! curated list and on seeded random inputs.

use std::io::Write as _;
use std::process::{Command, Stdio};

use lucid_base::{json, number};
use serde_json::{Value, json};

/// Runs `script` in bun with `input` on stdin and reads its stdout as JSON.
fn bun(script: &str, input: &Value) -> Vec<Value> {
    let mut child = Command::new("bun")
        .args(["-e", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun is on PATH");
    let mut stdin = child.stdin.take().expect("piped");
    stdin
        .write_all(input.to_string().as_bytes())
        .expect("bun reads its input");
    drop(stdin);
    let out = child.wait_with_output().expect("bun exits");
    assert!(out.status.success(), "bun failed: {}", out.status);
    serde_json::from_slice(&out.stdout).expect("bun prints JSON")
}

/// xorshift64*: the same inputs on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n).expect("small")).expect("below n")
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
}

#[test]
fn diff_to_fixed() {
    let mut rng = Rng(0x10_F1_ED);
    let mut cases: Vec<(f64, usize)> = Vec::new();
    for x in [
        0.0,
        -0.0,
        0.5,
        1.005,
        1.25,
        -1.25,
        99.95,
        5e-324,
        1e-7,
        123.456,
        1e20,
        1e21,
        -1e21,
        1.234_567_890_123_456_8e300,
        f64::MAX,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        cases.extend([0, 1, 2, 8, 25, 100].map(|d| (x, d)));
    }
    for _ in 0..4_000 {
        // Any bit pattern at all.
        cases.push((f64::from_bits(rng.next()), rng.below(10)));
    }
    for _ in 0..12_000 {
        // k / 2^s: exact ties and their neighbours, small and near the limit of a double's fraction.
        let shift = i32::try_from(rng.below(12)).expect("small");
        let bits = rng.below(53) + 1;
        let k = u32::try_from(rng.next() >> 32).expect("32 bits");
        let wide = rng.next() % (1_u64 << bits);
        let whole = format!("{wide}").parse::<f64>().expect("an integer");
        let numerator = if rng.below(2) == 0 {
            f64::from(k % 100_000)
        } else {
            whole
        };
        let sign = if rng.below(2) == 0 { 1.0 } else { -1.0 };
        let x = sign * numerator / 2f64.powi(shift);
        let x = match rng.below(4) {
            0 => x.next_up(),
            1 => x.next_down(),
            _ => x,
        };
        cases.push((x, rng.below(12)));
    }

    let input: Vec<Value> = cases
        .iter()
        .map(|&(x, d)| json!([x.to_bits().to_string(), d]))
        .collect();
    let want = bun(
        "const view = new DataView(new ArrayBuffer(8));
         const out = JSON.parse(await Bun.stdin.text()).map(([bits, d]) => {
           view.setBigUint64(0, BigInt(bits));
           return view.getFloat64(0).toFixed(d);
         });
         process.stdout.write(JSON.stringify(out));",
        &Value::Array(input),
    );
    assert_eq!(want.len(), cases.len());
    for (&(x, d), want) in cases.iter().zip(&want) {
        assert_eq!(
            number::to_fixed(x, d),
            want.as_str().expect("a string"),
            "({x:?}).toFixed({d})"
        );
    }
}

/// Whether `JSON.stringify` wrote a `null` anywhere, as it does for `Infinity`.
fn has_null(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Array(a) => a.iter().any(has_null),
        Value::Object(o) => o.values().any(has_null),
        _ => false,
    }
}

/// Same value as far as JSON goes: numbers compare as doubles, objects ignore key order.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

/// Hand-picked edges, then seeded random numbers, token soup and documents made of the hard parts.
fn json_corpus() -> Vec<String> {
    let mut rng = Rng(0x0015_0717);
    let mut docs: Vec<String> = [
        "1e999",
        "-1e999",
        "1e400",
        r#"["\ud800",1e999]"#,
        "1e-999",
        "0e99999999999999999999",
        "-0",
        "[1e999]",
        r#"{"a":1,"a":2}"#,
        r#""\ud800""#,
        r#"{"b":"x\udc00y","a":"\ud83e\udd80"}"#,
        "\u{feff}1",
        "1.",
        "01",
        "+1",
        "NaN",
        "Infinity",
        "\"\u{7f}\"",
        "\"a\tb\"",
        " 1 ",
        "\u{a0}1",
        "123456789012345678901234567890",
        "18446744073709551615",
        "9007199254740993",
        "2.2250738585072011e-308",
        "1.7976931348623159e308",
        "0.1000000000000000055511151231257827",
        r#""\x""#,
        r#""\u12g4""#,
        r#""\u+123""#,
    ]
    .map(str::to_owned)
    .to_vec();
    docs.push(format!("1{}", "0".repeat(400)));
    docs.push(format!("0.{}1e400", "0".repeat(400)));
    // Random number literals: rounding of long mantissas, overflow and underflow.
    for _ in 0..3_000 {
        let mut n = rng.pick(&["", "-"]).to_owned();
        n.push_str(&(rng.next() % 1_000_000_000_000).to_string());
        if rng.below(2) == 0 {
            n.push('.');
            n.push_str(&rng.next().to_string());
        }
        if rng.below(2) == 0 {
            n.push_str(rng.pick(&["e", "E", "e+", "e-"]));
            n.push_str(&rng.below(360).to_string());
        }
        docs.push(format!("[{n}]"));
    }
    // Random soup of JSON pieces: what one side refuses the other must refuse, and what both take must agree.
    let pieces = [
        "[", "]", "{", "}", ",", ":", "\"", "\"", "\"", "\\", "\\u", "d800", "dc00", "0041", "1",
        "0", "9", "e", "999", "-", "+", ".", "true", "null", " ", "a", "é",
    ];
    for _ in 0..12_000 {
        docs.push((0..=rng.below(9)).map(|_| rng.pick(&pieces)).collect());
    }
    // Well-formed documents made of the hard parts.
    let strings = [
        r"\ud800", r"\udc00", r"\ud83e", r"\udd80", r"\\", r#"\""#, r"\n", "1e999", "a", "🦀",
    ];
    let numbers = [
        "1e999",
        "-1e999",
        "0",
        "1.5",
        "1e-999",
        "12345678901234567890",
    ];
    for _ in 0..3_000 {
        let mut string = || {
            let body: String = (0..rng.below(5)).map(|_| rng.pick(&strings)).collect();
            format!("\"{body}\"")
        };
        let (key, value) = (string(), string());
        let number = rng.pick(&numbers);
        docs.push(format!("{{{key}:[{value},{number}]}}"));
    }
    docs
}

#[test]
fn diff_json_parse() {
    let docs = json_corpus();
    // Strings become well formed, as the Rust reader makes them; `JSON.stringify` writes `Infinity` as null.
    let want = bun(
        "const canon = (v) =>
           typeof v === 'string' ? v.toWellFormed()
           : Array.isArray(v) ? v.map(canon)
           : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k.toWellFormed(), canon(x)]))
           : v;
         const out = JSON.parse(await Bun.stdin.text()).map((text) => {
           try { return { ok: canon(JSON.parse(text)) }; } catch { return { err: true }; }
         });
         process.stdout.write(JSON.stringify(out));",
        &json!(docs),
    );
    assert_eq!(want.len(), docs.len());
    let (mut accepted, mut unheld) = (0, 0);
    for (doc, want) in docs.iter().zip(&want) {
        match (json::parse(doc), want.get("ok")) {
            (Ok(got), Some(value)) => {
                // Two lone surrogates as keys of one object collapse into one U+FFFD key.
                let collapsed = doc.matches(r"\ud").count() > 1 && doc.starts_with('{');
                assert!(same(&got, value) || collapsed, "{doc:?}: {got} != {value}");
                accepted += 1;
            }
            (Err(json::Error::Invalid(_)), None) => {}
            // Valid for JavaScript, and too big for Rust: these inputs are never nested past the guard.
            (Err(json::Error::Unheld(_)), Some(value)) if has_null(value) => unheld += 1,
            (got, value) => panic!("{doc:?}: rust {got:?}, bun {value:?}"),
        }
    }
    assert!(accepted > 3_000, "only {accepted} documents parsed");
    assert!(unheld > 500, "only {unheld} documents were too big");
}
