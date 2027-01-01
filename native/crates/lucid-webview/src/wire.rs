// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! [`Command`]s and [`Event`]s as bytes: a JSON head and a body, for the web view library that a Linux package loads
//! when the first page opens ([`crate::library`]). No Rust type crosses to it, so nothing depends on how the two
//! were compiled.

use serde_json::{Value, json};

#[cfg(any(test, web_host))]
use crate::agent::AgentWindow;
#[cfg(any(test, not(web_host)))]
use crate::message::LucidMessage;
use crate::views::{Command, Event, Source, ViewId};
#[cfg(any(test, web_host))]
use crate::window::OldWindow;

/// One message: the head as JSON text, and the bytes that go with it.
pub(crate) type Parts = (String, Vec<u8>);

#[cfg(any(test, not(web_host)))]
pub(crate) fn command_out(command: Command) -> Parts {
    let (id, mut head, body) = match command {
        Command::Load(
            id,
            Source::Document {
                mime,
                body,
                sandbox,
            },
        ) => (
            id,
            json!({ "do": "document", "mime": mime, "sandbox": sandbox }),
            body,
        ),
        Command::Load(id, Source::Remote { url, sandbox }) => (
            id,
            json!({ "do": "remote", "url": url, "sandbox": sandbox }),
            Vec::new(),
        ),
        Command::Load(id, Source::Window(w)) => (
            id,
            json!({
                "do": "window",
                "engine": w.engine,
                "token": w.token,
                "ticket": w.ticket,
                "place": w.place,
                "calls": w.calls,
                "store": w.store.to_string_lossy(),
            }),
            Vec::new(),
        ),
        Command::Load(id, Source::Agent(a)) => (
            id,
            json!({ "do": "agent", "port": a.engine_port, "store": a.store.to_string_lossy() }),
            Vec::new(),
        ),
        Command::Ask(id, n, what) => (id, json!({ "do": "ask", "n": n, "what": what }), Vec::new()),
        Command::Call(id, call) => (id, json!({ "do": "call", "call": call }), Vec::new()),
        Command::Shot(id) => (id, json!({ "do": "shot" }), Vec::new()),
        Command::Blur(id) => (id, json!({ "do": "blur" }), Vec::new()),
        Command::Close(id) => (id, json!({ "do": "close" }), Vec::new()),
    };
    head["id"] = id.number().into();
    (head.to_string(), body)
}

#[cfg(any(test, web_host))]
pub(crate) fn command_in(head: &[u8], body: &[u8]) -> Option<Command> {
    let mut head: Value = serde_json::from_slice(head).ok()?;
    let id = ViewId::from_number(head["id"].as_u64()?);
    let text = |k: &str| head[k].as_str();
    Some(match text("do")? {
        "document" => Command::Load(
            id,
            Source::Document {
                mime: fixed(text("mime")?),
                body: body.to_vec(),
                // Left out or of another type is not the same as none.
                sandbox: match head.get("sandbox")? {
                    Value::Null => None,
                    s => Some(fixed(s.as_str()?)),
                },
            },
        ),
        "remote" => Command::Load(
            id,
            Source::Remote {
                url: text("url")?.to_owned(),
                sandbox: fixed(text("sandbox")?),
            },
        ),
        "window" => {
            let own = |k| text(k).map(str::to_owned);
            Command::Load(
                id,
                Source::Window(Box::new(OldWindow {
                    engine: own("engine")?,
                    token: own("token")?,
                    ticket: own("ticket")?,
                    place: own("place")?,
                    calls: head["calls"]
                        .as_array()?
                        .iter()
                        .map(|c| c.as_str().map(str::to_owned))
                        .collect::<Option<_>>()?,
                    store: own("store")?.into(),
                })),
            )
        }
        "agent" => Command::Load(
            id,
            Source::Agent(AgentWindow {
                engine_port: head["port"].as_u64()?.try_into().ok()?,
                store: text("store")?.into(),
            }),
        ),
        "ask" => Command::Ask(
            id,
            head["n"].as_u64()?,
            serde_json::from_value(head.get_mut("what")?.take()).ok()?,
        ),
        "call" => Command::Call(id, head.get_mut("call")?.take()),
        "shot" => Command::Shot(id),
        "blur" => Command::Blur(id),
        "close" => Command::Close(id),
        _ => return None,
    })
}

#[cfg(any(test, web_host))]
pub(crate) fn event_out(id: ViewId, event: Event) -> Parts {
    let (mut head, body) = match event {
        Event::Loaded => (json!({ "say": "loaded" }), Vec::new()),
        Event::Message(m) => (
            json!({ "say": "message", "kind": m.kind, "fields": m.fields }),
            Vec::new(),
        ),
        Event::Failed(why) => (json!({ "say": "failed", "why": why }), Vec::new()),
        Event::Shot(Ok(png)) => (json!({ "say": "shot" }), png),
        Event::Shot(Err(why)) => (json!({ "say": "no-shot", "why": why }), Vec::new()),
        Event::Closed => (json!({ "say": "closed" }), Vec::new()),
    };
    head["id"] = id.number().into();
    (head.to_string(), body)
}

#[cfg(any(test, not(web_host)))]
pub(crate) fn event_in(head: &[u8], body: &[u8]) -> Option<(ViewId, Event)> {
    let mut head: Value = serde_json::from_slice(head).ok()?;
    let id = ViewId::from_number(head["id"].as_u64()?);
    let text = |k: &str| head[k].as_str().map(str::to_owned);
    let event = match text("say")?.as_str() {
        "loaded" => Event::Loaded,
        "message" => {
            let kind = text("kind")?;
            let Value::Object(fields) = head.get_mut("fields")?.take() else {
                return None;
            };
            Event::Message(LucidMessage { kind, fields })
        }
        "failed" => Event::Failed(text("why")?),
        "shot" => Event::Shot(Ok(body.to_vec())),
        "no-shot" => Event::Shot(Err(text("why")?)),
        "closed" => Event::Closed,
        _ => return None,
    };
    Some((id, event))
}

/// `text` for the rest of the run. There are few different ones: MIME types and `sandbox` attributes of ours.
#[cfg(any(test, web_host))]
fn fixed(text: &str) -> &'static str {
    use std::collections::BTreeSet;
    use std::sync::{Mutex, PoisonError};

    static KNOWN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(s) = known.get(text) {
        return s;
    }
    let s: &'static str = text.to_owned().leak();
    known.insert(s);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{Do, Modifier, Mouse};

    const ID: ViewId = ViewId::from_number(7);

    #[test]
    fn every_command_arrives_as_it_was_sent() {
        let document = |sandbox| Source::Document {
            mime: "text/html",
            body: vec![0, 255, b'"'],
            sandbox,
        };
        let remote = Source::Remote {
            url: "https://x/?a=\"\u{fc}\"".into(),
            sandbox: "",
        };
        for command in [
            Command::Load(ID, document(None)),
            Command::Load(ID, document(Some(""))),
            Command::Load(ID, document(Some("allow-scripts"))),
            Command::Load(ID, remote),
            Command::Call(ID, json!({ "layout": { "w": 1.5 } })),
            Command::Load(
                ID,
                Source::Window(Box::new(OldWindow {
                    engine: "http://127.0.0.1:7811".into(),
                    token: "t\"".into(),
                    ticket: "k".into(),
                    place: "world".into(),
                    calls: vec!["a".into(), "b".into()],
                    store: "/home/\u{fc}/x y".into(),
                })),
            ),
            Command::Load(
                ID,
                Source::Agent(AgentWindow {
                    engine_port: 5319,
                    store: "/home/\u{fc}/x y".into(),
                }),
            ),
            Command::Ask(ID, 1, Do::Load("https://x/\"".into())),
            Command::Ask(ID, 2, Do::Mouse(Mouse::Drag, 1.5, 0.0)),
            Command::Ask(ID, 3, Do::Key("a".into(), vec![Modifier::Control])),
            Command::Ask(ID, 4, Do::Shot(1100)),
            Command::Ask(ID, 5, Do::Size),
            Command::Shot(ID),
            Command::Blur(ID),
            Command::Close(ID),
        ] {
            let (head, body) = command_out(command.clone());
            assert_eq!(command_in(head.as_bytes(), &body), Some(command));
        }
    }

    #[test]
    fn every_event_arrives_as_it_was_sent() {
        let message =
            crate::message::parse(r#"{"__lucid":"k","say":"closed","id":9}"#).expect("message");
        for event in [
            Event::Loaded,
            Event::Message(message),
            Event::Failed("no".into()),
            Event::Shot(Ok(vec![1, 2])),
            Event::Shot(Err("why".into())),
            Event::Closed,
        ] {
            let (head, body) = event_out(ID, event.clone());
            assert_eq!(event_in(head.as_bytes(), &body), Some((ID, event)));
        }
    }

    /// A document whose `sandbox` got lost must not load without one.
    #[test]
    fn a_document_without_a_word_on_its_sandbox_is_refused() {
        for head in [
            r#"{"id":1,"do":"document","mime":"text/html"}"#,
            r#"{"id":1,"do":"document","mime":"text/html","sandbox":1}"#,
            r#"{"id":1,"do":"remote","url":"https://x"}"#,
            "{}",
            "",
        ] {
            assert_eq!(command_in(head.as_bytes(), b""), None, "{head}");
        }
    }
}
