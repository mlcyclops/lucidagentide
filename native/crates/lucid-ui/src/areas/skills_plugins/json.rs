// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Engine reply helpers over `serde_json`, shaped like the renderer's `getData` and `post`.

pub(crate) use serde_json::Value;

/// The `data` of an `{ ok, data }` envelope as the renderer reads it: `body?.data ?? null`.
/// `None` for unparsable bodies and a null or missing `data`.
pub(crate) fn envelope_data(body: &str) -> Option<Value> {
    match serde_json::from_str::<Value>(body).ok()? {
        Value::Object(mut m) => m.remove("data").filter(|v| !v.is_null()),
        _ => None,
    }
}

/// `String(x ?? "")` of a string member.
pub(crate) fn str_or_empty(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// `s` as a JSON string literal.
pub(crate) fn quote(s: &str) -> String {
    Value::from(s).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_envelopes_like_get_data() {
        let v = envelope_data(r#"{"ok":true,"data":[{"name":"a\"b"}]}"#).expect("data");
        assert_eq!(str_or_empty(&v[0], "name"), "a\"b");
        assert_eq!(str_or_empty(&v[0], "missing"), "");
        assert_eq!(envelope_data(r#"{"ok":true,"data":null}"#), None);
        assert_eq!(envelope_data("<html>"), None);
        assert_eq!(envelope_data(&"[".repeat(500)), None);
    }

    #[test]
    fn quotes_like_json_stringify() {
        assert_eq!(
            quote("a\"\\\n\u{1}\u{7f}é"),
            "\"a\\\"\\\\\\n\\u0001\u{7f}é\""
        );
    }
}
