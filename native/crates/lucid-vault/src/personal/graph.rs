// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The graph inside a personal store (`PersonalGraph` of `harness/personal/store.ts`).
//!
//! An entry is its JSON object as it was read, so nothing of it is lost when it is written again: a field this build
//! does not know, a field of another type than it should be, the order of the fields. The accessors give the known
//! fields; a string that is missing reads as `""`. A new entry is built with [`Object::with`], in the order the
//! TypeScript store writes its fields.

use super::json::{self, Object, Text, Value};
use super::{Error, Which};

macro_rules! entry {
    ($(#[$doc:meta])* $name:ident { $($field:ident),+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Default, PartialEq)]
        #[expect(clippy::exhaustive_structs, reason = "the object is the entry")]
        pub struct $name(pub Object);

        impl $name {
            $(
                #[doc = concat!("`", stringify!($field), "`")]
                pub fn $field(&self) -> &Text {
                    self.0.text(stringify!($field))
                }
            )+
        }
    };
}

entry!(
    /// A node: `PersonalEntity`.
    Entity {
        id,
        name,
        kind,
        trust_label,
        created_at
    }
);
entry!(
    /// A statement about a node: `PersonalFact`.
    Fact {
        id,
        entity_id,
        statement,
        scope,
        trust_label,
        status,
        promoted_at
    }
);
entry!(
    /// A named edge between two nodes: `PersonalLink`.
    Link {
        id,
        from_entity_id,
        to_entity_id,
        relation,
        created_at
    }
);
entry!(
    /// One audited export: `PersonalExportEvent`. Its other fields are read from the object.
    Export { id, kind, at }
);

impl Entity {
    /// `confidence`; `None` where the store has `null` (TypeScript writes NaN so).
    pub fn confidence(&self) -> Option<f64> {
        self.0.number("confidence")
    }
}

impl Fact {
    /// `confidence`; `None` where the store has `null` (TypeScript writes NaN so).
    pub fn confidence(&self) -> Option<f64> {
        self.0.number("confidence")
    }

    /// `source_session_id`
    pub fn source_session_id(&self) -> Option<&Text> {
        self.0.opt_text("source_session_id")
    }

    /// `source_run_id`
    pub fn source_run_id(&self) -> Option<&Text> {
        self.0.opt_text("source_run_id")
    }

    /// `provenance_artifact_id`
    pub fn provenance_artifact_id(&self) -> Option<&Text> {
        self.0.opt_text("provenance_artifact_id")
    }
}

/// The decrypted graph of one store.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Graph {
    which: Which,
    /// The nodes.
    pub entities: Vec<Entity>,
    /// The facts, forgotten ones too.
    pub facts: Vec<Fact>,
    /// The edges.
    pub links: Vec<Link>,
    /// The export trail, oldest first.
    pub exports: Vec<Export>,
    /// Top-level members this build does not know.
    pub extra: Object,
}

impl Graph {
    /// The empty graph of a store.
    pub fn new(which: Which) -> Self {
        Self {
            which,
            entities: Vec::new(),
            facts: Vec::new(),
            links: Vec::new(),
            exports: Vec::new(),
            extra: Object::new(),
        }
    }

    /// The store this graph belongs to. CUI facts belong to the CUI store and no other (ADR-0014): whatever adds a
    /// fact checks this.
    pub fn which(&self) -> Which {
        self.which
    }

    /// The graph of a decrypted document. A list that is missing or `null` is empty, as in TypeScript.
    ///
    /// # Errors
    /// [`Error::Damaged`] when the document is not an object of lists of objects.
    pub fn decode(plain: &[u8], which: Which) -> Result<Self, Error> {
        let bad = Error::Damaged("the graph is not readable");
        let Some(Value::Object(mut document)) = json::parse(plain) else {
            return Err(bad);
        };
        let mut list = |name: &str| match document.remove(name) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .into_iter()
                .map(|item| match item {
                    Value::Object(o) => Ok(o),
                    _ => Err(Error::Damaged("an entry of the graph is not an object")),
                })
                .collect(),
            Some(_) => Err(Error::Damaged("a list of the graph is not a list")),
        };
        Ok(Self {
            which,
            entities: list("entities")?.into_iter().map(Entity).collect(),
            facts: list("facts")?.into_iter().map(Fact).collect(),
            links: list("links")?.into_iter().map(Link).collect(),
            exports: list("exports")?.into_iter().map(Export).collect(),
            extra: document,
        })
    }

    /// The document `JSON.stringify` would give.
    pub fn encode(&self) -> String {
        fn list<T>(out: &mut String, name: &str, items: &[T], object: impl Fn(&T) -> &Object) {
            out.push_str(name);
            json::write_array(items, out, |item, out| object(item).write(out));
        }
        let mut out = String::new();
        list(&mut out, r#"{"entities":"#, &self.entities, |e| &e.0);
        list(&mut out, r#","facts":"#, &self.facts, |f| &f.0);
        list(&mut out, r#","links":"#, &self.links, |l| &l.0);
        list(&mut out, r#","exports":"#, &self.exports, |e| &e.0);
        let mut extra = String::new();
        self.extra.write(&mut extra);
        match extra.strip_prefix('{') {
            Some(rest) if rest != "}" => {
                out.push(',');
                out.push_str(rest);
            }
            _ => out.push('}'),
        }
        out
    }
}
