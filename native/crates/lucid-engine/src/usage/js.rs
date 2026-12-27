// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! JSON and time as JavaScript writes them. The two engines share files and clients, so a number must read the same
//! whichever of them wrote it.

use std::io;

use jiff::Timestamp;
use serde::Serialize as _;
use serde_json::Value;
use serde_json::ser::{Formatter, Serializer};

/// Numbers as `String(x)` writes them; serde alone writes `1.0` and `1e300` where JavaScript writes `1` and `1e+300`.
/// What is not finite is `null` before it reaches here, as in `JSON.stringify`.
struct JsNumbers;

impl Formatter for JsNumbers {
    fn write_f64<W: ?Sized + io::Write>(&mut self, out: &mut W, value: f64) -> io::Result<()> {
        out.write_all(lucid_session::util::js_num(value).as_bytes())
    }
}

/// `JSON.stringify(value)`.
pub(crate) fn stringify(value: &Value) -> Vec<u8> {
    let mut out = Vec::with_capacity(1024);
    value
        .serialize(&mut Serializer::with_formatter(&mut out, JsNumbers))
        .expect("a Value serializes into memory");
    out
}

/// `new Date(ms).toISOString()`.
pub(crate) fn iso(ms: i64) -> String {
    Timestamp::from_millisecond(ms)
        .unwrap_or(Timestamp::UNIX_EPOCH)
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// `Date.now()`.
pub(crate) fn now_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

/// `stats.mtimeMs`: what the TypeScript engine puts into the files the two share.
pub(crate) fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    let Ok(modified) = meta.modified() else {
        return 0.0;
    };
    let ts = Timestamp::try_from(modified).unwrap_or(Timestamp::UNIX_EPOCH);
    let seconds = ts.as_second();
    let nanos = ts.subsec_nanosecond();
    // Both halves are exact as doubles for any file time of this era.
    #[expect(
        clippy::cast_precision_loss,
        clippy::as_conversions,
        reason = "as node computes it"
    )]
    let seconds = seconds as f64;
    seconds * 1e3 + f64::from(nanos) / 1e6
}

/// A count as a JSON number.
pub(crate) fn count(n: usize) -> Value {
    Value::from(u64::try_from(n).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn numbers_are_written_as_javascript_writes_them() {
        let value =
            json!({ "a": 1.0, "b": 0.1, "c": 1e300, "d": 1e-7, "e": -0.0, "f": f64::NAN, "g": 2 });
        assert_eq!(
            String::from_utf8(stringify(&value)).expect("UTF-8"),
            r#"{"a":1,"b":0.1,"c":1e+300,"d":1e-7,"e":0,"f":null,"g":2}"#
        );
    }

    #[test]
    fn times_are_written_as_to_iso_string_writes_them() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_766_500_000_007), "2025-12-23T14:26:40.007Z");
    }
}
