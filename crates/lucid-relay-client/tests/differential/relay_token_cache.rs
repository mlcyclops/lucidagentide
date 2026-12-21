//! Differential check for `relay_token_cache`: runs the Rust port on every fixture input.
//! Each case is a script of clock moves and cache calls; the recorded get/present results must match.
use lucid_relay_client::relay_token_cache::RelayTokenCache;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

pub fn run(cases: &[Value]) {
    for (i, c) in cases.iter().enumerate() {
        let input = &c["input"];
        let clock = Arc::new(AtomicI64::new(input["start"].as_i64().unwrap()));
        let read = clock.clone();
        let mut cache = RelayTokenCache::new(
            Some(Arc::new(move || read.load(Ordering::SeqCst))),
            input["skewMs"].as_i64(),
        );
        let mut out = vec![];
        for op in input["ops"].as_array().unwrap() {
            match op[0].as_str().unwrap() {
                "clock" => clock.store(op[1].as_i64().unwrap(), Ordering::SeqCst),
                "set" => cache.set(op[1].as_str().unwrap(), op[2].as_i64().unwrap()),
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
