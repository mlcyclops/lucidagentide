//! Differential check for `relay_token_cache`: runs the Rust port on every fixture input.
//! Each case is a script of clock moves and cache calls; the recorded get/present results must match.
use lucid_relay_client::relay_token_cache::RelayTokenCache;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

pub(crate) fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let input = &c["input"];
        let clock = Arc::new(AtomicI64::new(
            input["start"]
                .as_i64()
                .expect("relay_token_cache fixture: input.start is an integer"),
        ));
        let read = Arc::clone(&clock);
        let mut cache = RelayTokenCache::new(
            Some(Arc::new(move || read.load(Ordering::SeqCst))),
            input["skewMs"].as_i64(),
        );
        let mut out = vec![];
        let ops = input["ops"]
            .as_array()
            .expect("relay_token_cache fixture: input.ops is an array");
        for op in ops {
            let int = |k: usize| {
                op[k].as_i64().unwrap_or_else(|| {
                    panic!("relay_token_cache case {i}: op arg {k} not an integer: {op}")
                })
            };
            match op[0]
                .as_str()
                .unwrap_or_else(|| panic!("case {i}: op name not a string: {op}"))
            {
                "clock" => clock.store(int(1), Ordering::SeqCst),
                "set" => cache.set(
                    op[1]
                        .as_str()
                        .unwrap_or_else(|| panic!("case {i}: set token not a string: {op}")),
                    int(2),
                ),
                "clear" => cache.clear(),
                "get" => out.push(json!(cache.get())),
                "present" => out.push(json!(cache.present())),
                o => panic!("relay_token_cache script case {i}: unknown op {o}"),
            }
        }
        assert_eq!(
            Value::Array(out),
            c["output"],
            "relay_token_cache script case {i}"
        );
    }
}
