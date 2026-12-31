// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `__lucid` postMessage envelope (`desktop/renderer/app.ts:11618`, `:12253`).
//!
//! In Electron a frame calls `parent.postMessage({__lucid: kind, ...}, "*")`. A native view
//! has no parent, so [`BRIDGE_SCRIPT`] makes `window.parent.postMessage` forward to the
//! host IPC channel, and the host answers with [`to_page_script`].

use serde_json::{Map, Value};

/// Init script: route `parent.postMessage(data)` to `window.ipc.postMessage(JSON)` (wry IPC).
pub const BRIDGE_SCRIPT: &str = "Object.defineProperty(window,'parent',{configurable:false,value:{postMessage:(d)=>window.ipc.postMessage(JSON.stringify(d))}});";

/// One message from a page.
#[derive(Debug, Clone, PartialEq)]
pub struct LucidMessage {
    /// The `__lucid` kind, for example `preview-size`.
    pub kind: String,
    /// The other fields of the object.
    pub fields: Map<String, Value>,
}

/// Why an IPC body is not a `__lucid` message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ParseError {
    /// The body is not JSON.
    NotJson,
    /// The JSON is not an object.
    NotObject,
    /// The object has no string `__lucid` field.
    MissingKind,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotJson => "IPC body is not JSON",
            Self::NotObject => "IPC body is not a JSON object",
            Self::MissingKind => "IPC body has no string __lucid field",
        })
    }
}

impl std::error::Error for ParseError {}

/// Parse an IPC body. Pages are untrusted, so callers validate each field they read.
///
/// # Errors
/// [`ParseError`] when the body is not a JSON object with a string `__lucid`.
pub fn parse(body: &str) -> Result<LucidMessage, ParseError> {
    let Value::Object(mut fields) = serde_json::from_str(body).map_err(|_| ParseError::NotJson)?
    else {
        return Err(ParseError::NotObject);
    };
    let Some(Value::String(kind)) = fields.remove("__lucid") else {
        return Err(ParseError::MissingKind);
    };
    Ok(LucidMessage { kind, fields })
}

/// [`parse`] for a message of the frame around a page: `None` unless it carries `ticket`. The page
/// inside can reach the same channel without our frame, and does not know it.
pub fn ticketed(body: &str, ticket: &str) -> Option<LucidMessage> {
    let mut message = parse(body).ok()?;
    let carried = message.fields.remove("lucidTicket")?;
    (!ticket.is_empty() && carried.as_str() == Some(ticket)).then_some(message)
}

/// Script that delivers `{__lucid: kind, ...fields}` to the page as a `message` event.
pub fn to_page_script(kind: &str, mut fields: Map<String, Value>) -> String {
    fields.insert("__lucid".into(), Value::String(kind.into()));
    // JSON is a JS expression, so the payload cannot break out of the call.
    format!(
        "window.dispatchEvent(new MessageEvent('message',{{data:{}}}));",
        Value::Object(fields)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_lucid_objects() {
        let m = parse(r#"{"__lucid":"preview-size","w":10}"#).expect("parsed");
        assert_eq!(m.kind, "preview-size");
        assert_eq!(m.fields["w"], 10);
        assert_eq!(parse(r#"{"__lucid":1}"#), Err(ParseError::MissingKind));
        assert_eq!(parse(r#"["__lucid"]"#), Err(ParseError::NotObject));
        assert_eq!(parse("nope"), Err(ParseError::NotJson));
    }

    #[test]
    fn a_message_without_the_ticket_is_dropped() {
        let m = ticketed(r#"{"__lucid":"host-pick","lucidTicket":"K1"}"#, "K1").expect("ours");
        assert!(m.kind == "host-pick" && m.fields.is_empty());
        for forged in [
            r#"{"__lucid":"host-pick"}"#,
            r#"{"__lucid":"host-pick","lucidTicket":"K2"}"#,
            r#"{"__lucid":"host-pick","lucidTicket":["K1"]}"#,
        ] {
            assert_eq!(ticketed(forged, "K1"), None, "{forged}");
        }
        assert_eq!(ticketed(r#"{"__lucid":"k","lucidTicket":""}"#, ""), None);
    }

    #[test]
    fn outbound_script_escapes_payload() {
        let mut f = Map::new();
        f.insert("x".into(), Value::String("'));alert(1)//</script>".into()));
        let js = to_page_script("preview-zoom-mode", f);
        assert!(js.contains(r#""__lucid":"preview-zoom-mode""#));
        assert!(js.contains(r#""x":"'));alert(1)//</script>""#));
    }
}
