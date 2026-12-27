// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! An object with many keys reads in linear time, and repeated keys land as in `JSON.parse`.

use lucid_policy::json::Value;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

#[test]
fn char_json_many_keys_read_fast_and_repeats_keep_first_place_and_last_value() {
    const KEYS: u32 = 100_000;
    let mut text = String::from("{\"k0\":-1");
    for i in 0..KEYS {
        write!(text, ",\"k{i}\":{i}").expect("write to a string");
    }
    text.push_str(",\"k1\":-2}");
    let started = Instant::now();
    let Ok(Value::Object(rows)) = Value::parse(&text) else {
        panic!("an object");
    };
    // A scan per key takes minutes in a debug build; one lookup per key, well under a second.
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert_eq!(rows.len(), 100_000);
    let row = |i: usize| (rows[i].0.as_str(), rows[i].1.as_f64());
    assert_eq!(row(0), ("k0", Some(0.0)));
    assert_eq!(row(1), ("k1", Some(-2.0)));
    assert_eq!(row(99_999), ("k99999", Some(99_999.0)));
}
