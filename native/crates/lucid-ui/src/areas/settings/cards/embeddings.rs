// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Semantic search" card (`secEmbeddings`, `saveEmbeddings`, `testEmbeddings`,
//! `reindexEmbeddings` in `desktop/renderer/app.ts`, ADR-0221): point knowledge RAG at an
//! OpenAI-compatible `/embeddings` endpoint. The engine owns the config (`/api/embeddings-config`)
//! and decides whether an embedder is `active`; the card shows that and sends the form.

use egui::{Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{Span, note_badge, toggle};
use lucid_ui_kit::parts::{Button, ButtonKind, TextInput, Tone};
use lucid_ui_kit::type_scale::{CAPTION, SMALL};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, b, ready, s};
use super::super::form::{
    COL_GAP, bare_row, field_row, field_width, icon_btn, marks, note_lead, pick, trail_width,
};
use super::{Card, CardReq};
use crate::areas::{AreaCtx, EngineCall};

/// The auth choices (`#embAuth`): wire value and label.
const AUTH: [(&str, &str); 3] = [
    ("none", "No auth (local)"),
    ("bearer", "Bearer key"),
    ("apikey", "API-key header"),
];

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Embeddings {
        cfg: Fetch::new("/api/embeddings-config"),
        ..Embeddings::default()
    })
}

/// The form as the user edits it, seeded from the engine's config.
/// A typed secret: its `Debug` never prints the value.
#[derive(Default)]
pub(super) struct Secret(pub(super) String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "Secret(empty)"
        } else {
            "Secret(<redacted>)"
        })
    }
}

#[derive(Debug, Default)]
struct Form {
    enabled: bool,
    base: String,
    model: String,
    dim: String,
    /// Index into [`AUTH`].
    auth: usize,
    key: Secret,
    /// The engine holds a vault reference for the key (`vaultRef`).
    has_ref: bool,
    vault_ref: String,
}

impl Form {
    fn from_cfg(c: &Value) -> Self {
        let auth = AUTH
            .iter()
            .position(|(v, _)| *v == s(c, "authKind"))
            .unwrap_or(0);
        let dim = c.get("dim").and_then(Value::as_u64).unwrap_or(768);
        Self {
            enabled: b(c, "enabled"),
            base: s(c, "baseUrl").to_owned(),
            model: s(c, "model").to_owned(),
            dim: if dim == 0 {
                String::new()
            } else {
                dim.to_string()
            },
            auth,
            key: Secret::default(),
            has_ref: !s(c, "vaultRef").is_empty(),
            vault_ref: s(c, "vaultRef").to_owned(),
        }
    }

    fn auth_kind(&self) -> &'static str {
        AUTH.get(self.auth).map_or("none", |a| a.0)
    }

    /// `Math.max(0, Math.floor(Number(dim) || 0))`.
    fn dim_num(&self) -> u64 {
        self.dim
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|d| d.is_finite() && *d > 0.0)
            .map_or(0, |d| d.floor().to_string().parse().unwrap_or(0))
    }
}

#[derive(Debug, Default)]
struct Embeddings {
    cfg: Fetch,
    /// Seeded once per landed config (`None` until then, and again after a save reloads it).
    form: Option<Form>,
    test: Call,
    save: Call,
    reindex: Call,
    /// The key store (`/api/vault/put`) that runs before a save carrying a typed key.
    vault: Call,
    /// What the save in flight asked for: (`enabled`, a cloud key was vaulted), for its toast.
    saving: (bool, bool),
    /// The config as it stood when Save was pressed.
    submitted: Value,
    /// The host and key the engine asked about: the next Save says yes to them.
    asked: Option<Value>,
    /// The key was typed for the save in flight, which says yes to the address beside it.
    typed: bool,
}

/// Base URL, model and dims, auth and key with Test and Save (`.prov-grid`). `busy` is Test's, then
/// Save's; returns which was pressed.
fn fields(ui: &mut Ui, form: &mut Form, busy: [bool; 2]) -> [bool; 2] {
    const DIM_W: f32 = 90.0;
    const AUTH_W: f32 = 160.0;
    let w = field_width(ui, DIM_W);
    let field = TextInput::new(&mut form.base, "Base URL").hint("e.g. http://localhost:11434/v1");
    field_row(ui, "Base URL", w, |ui| ui.add(field.width(w)), |_| {});
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        let quiet = look(ui.ctx()).txt_3;
        bare_labels(ui, w, ["Embedding model", "Dims"], quiet);
        let model =
            TextInput::new(&mut form.model, "Embedding model").hint("e.g. nomic-embed-text");
        let dim = TextInput::new(&mut form.dim, "Dims").hint("768");
        bare_row(
            ui,
            w,
            |ui| ui.add(model.width(w)),
            |ui| ui.add(dim.width(DIM_W)),
        );
    });
    let test = if busy[0] { "Testing…" } else { "Test" };
    let room = field_width(ui, trail_width(ui, &[&[("bolt", test), ("check", "Save")]]));
    let auth_w = AUTH_W.min(room / 2.0);
    let hint = if form.has_ref {
        "Key saved - blank keeps it"
    } else {
        "Stored in the OS vault"
    };
    let key_w = room - auth_w - COL_GAP;
    let mut picked = None;
    let now = form.auth_kind();
    let key = &mut form.key.0;
    let (_, pressed) = field_row(
        ui,
        "Auth and API key",
        auth_w,
        |ui| {
            let (r, p) = pick(ui, "Embedding auth", now, auth_w, &AUTH);
            picked = p;
            r
        },
        |ui| {
            let field = TextInput::new(key, "Embeddings API key").hint(hint);
            ui.add(field.secret().width(key_w));
            let mut press = |on: bool, icon, label, kind| {
                ui.add_enabled_ui(on, |ui| icon_btn(ui, icon, label, kind).clicked())
                    .inner
            };
            [
                press(!busy[0], "bolt", test, ButtonKind::Default),
                press(!busy[1], "check", "Save", ButtonKind::Ok),
            ]
        },
    );
    if let Some(i) = picked.and_then(|v| AUTH.iter().position(|(a, _)| *a == v)) {
        form.auth = i;
    }
    pressed
}

/// Two field labels on one line: over a field `w` wide and over the one beside it.
fn bare_labels(ui: &mut Ui, w: f32, labels: [&str; 2], ink: egui::Color32) {
    let style = SMALL.line(1.3);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = COL_GAP;
        for (label, width) in labels.into_iter().zip([w, 90.0]) {
            let size = vec2(width, style.line_px());
            ui.allocate_ui(size, |ui| {
                ui.set_width(width);
                style.line_label(ui, label, ink);
            });
        }
    });
}

impl Embeddings {
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.test.poll() {
            let d = r
                .ok()
                .and_then(|v| v.get("data").cloned())
                .unwrap_or(Value::Null);
            let dim = d.get("dim").and_then(Value::as_u64).filter(|n| *n > 0);
            if let (true, Some(dim)) = (b(&d, "ok"), dim) {
                if let Some(f) = &mut self.form {
                    f.dim = dim.to_string();
                }
                ctx.toast(
                    ToastOpts::new(
                        "Endpoint reachable",
                        format!(
                            "The model returned {dim}-dim vectors (set as Dim). Save to use it."
                        ),
                    )
                    .tone(ToastTone::Ok)
                    .timeout(5000.0),
                );
            } else {
                let why = Some(s(&d, "error"))
                    .filter(|e| !e.is_empty())
                    .unwrap_or("No response - check the base URL, model, and any key.");
                ctx.toast(
                    ToastOpts::new("Couldn't reach the endpoint", why)
                        .tone(ToastTone::Danger)
                        .timeout(6500.0),
                );
            }
        }
        if let Some(r) = self.save.poll() {
            let typed = std::mem::take(&mut self.typed);
            if let Some(ask) = r.as_ref().ok().and_then(|v| v.pointer("/data/confirm")) {
                self.asked = Some(ask.clone());
                if typed {
                    self.send_config(ctx);
                    return;
                }
                let host = s(ask, "origin");
                let why = format!(
                    "The stored key would go to {host}, which does not have it yet. If you know this host, press Save again to send it there."
                );
                ctx.toast(
                    ToastOpts::new("Not saved yet: confirm the host", why)
                        .tone(ToastTone::Warn)
                        .timeout(9000.0),
                );
                return;
            }
            let err = match &r {
                Ok(v) => match v.get("data") {
                    Some(d) => Some(s(d, "error").to_owned()).filter(|e| !e.is_empty()),
                    None => Some(s(v, "error").to_owned()),
                },
                Err(e) => Some(e.clone()),
            };
            if let Some(e) = err {
                ctx.toast(
                    ToastOpts::new("Not saved", e)
                        .tone(ToastTone::Danger)
                        .timeout(5000.0),
                );
            } else {
                // Reseed from the saved config in the reply (a reload keeps the old value shown
                // until it lands, so reseeding from it would drop a fresh `vaultRef`).
                let cfg = r
                    .ok()
                    .and_then(|v| v.get("data").and_then(|d| d.get("config")).cloned());
                self.form = cfg.map(|c| Form::from_cfg(&c));
                self.cfg.reload(ctx);
                // The original's toast also offers "Relaunch"/"Later" (kit toasts have no actions).
                let (title, desc) = if self.saving.1 {
                    (
                        "Semantic search saved",
                        "Cloud key vaulted - relaunch to apply, then re-ingest a KG to build the index.",
                    )
                } else if self.saving.0 {
                    (
                        "Semantic search saved",
                        "Applies now. Re-ingest a knowledge graph to build its semantic index.",
                    )
                } else {
                    ("Semantic search off", "Retrieval is lexical again.")
                };
                ctx.toast(
                    ToastOpts::new(title, desc)
                        .tone(ToastTone::Ok)
                        .timeout(6500.0),
                );
            }
        }
        self.land_vault(ctx);
        self.land_reindex(ctx);
    }

    fn land_reindex(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.reindex.poll() {
            let d = r
                .ok()
                .and_then(|v| v.get("data").cloned())
                .unwrap_or(Value::Null);
            if b(&d, "ok") {
                let n = |k: &str| d.get(k).and_then(Value::as_u64).unwrap_or(0);
                let (stored, kgs) = (n("stored"), n("kgs"));
                let desc = format!(
                    "{stored} passage{} across {kgs} knowledge graph{}.",
                    if stored == 1 { "" } else { "s" },
                    if kgs == 1 { "" } else { "s" }
                );
                ctx.toast(
                    ToastOpts::new("Semantic index rebuilt", desc)
                        .tone(ToastTone::Ok)
                        .timeout(5200.0),
                );
            } else {
                let why = Some(s(&d, "error"))
                    .filter(|e| !e.is_empty())
                    .unwrap_or("Enable semantic search first.");
                ctx.toast(
                    ToastOpts::new("Re-index didn't run", why)
                        .tone(ToastTone::Danger)
                        .timeout(5200.0),
                );
            }
        }
    }

    /// The key store landed: save with its ref, or say why nothing was saved.
    fn land_vault(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.vault.poll() {
            match r {
                Ok(v) if b(&v, "ok") => {
                    if let Some(f) = &mut self.form {
                        "embeddings_key".clone_into(&mut f.vault_ref);
                    }
                    self.submitted["vaultRef"] = json!("embeddings_key");
                    self.saving.1 = self.saving.0;
                    self.typed = true;
                    self.send_config(ctx);
                }
                r => {
                    let why = match &r {
                        Ok(v) => s(v, "error").to_owned(),
                        Err(e) => e.clone(),
                    };
                    ctx.toast(
                        ToastOpts::new("Couldn't save key", why)
                            .tone(ToastTone::Danger)
                            .timeout(5000.0),
                    );
                }
            }
        }
    }

    fn do_test(&mut self, ctx: &AreaCtx<'_>) {
        let Some(f) = &self.form else { return };
        let (base, model) = (f.base.trim(), f.model.trim());
        if base.is_empty() || model.is_empty() {
            ctx.toast(
                ToastOpts::new("Missing fields", "Base URL and model are required to test.")
                    .tone(ToastTone::Warn)
                    .timeout(3500.0),
            );
            return;
        }
        let mut body = json!({ "baseUrl": base, "model": model, "authKind": f.auth_kind() });
        if !f.key.0.is_empty() {
            body["secret"] = json!(f.key.0);
        }
        self.test.send(
            ctx,
            EngineCall::post("/api/embeddings/test", body.to_string()),
        );
    }

    fn do_save(&mut self, ctx: &AreaCtx<'_>) {
        let Some(f) = &self.form else { return };
        let (base, model, dim) = (f.base.trim(), f.model.trim(), f.dim_num());
        if f.enabled && (base.is_empty() || model.is_empty() || dim == 0) {
            ctx.toast(
                ToastOpts::new(
                    "Missing fields",
                    "Base URL, model, and dimension are required to enable semantic search.",
                )
                .tone(ToastTone::Warn)
                .timeout(4200.0),
            );
            return;
        }
        let kind = f.auth_kind();
        let mut cfg = json!({
            "enabled": f.enabled, "baseUrl": base, "model": model, "authKind": kind, "dim": dim,
        });
        if !f.vault_ref.is_empty() {
            cfg["vaultRef"] = json!(f.vault_ref);
        }
        // `credStore` in the original; the engine's UI vault route stores it the same way.
        let put = (kind != "none" && !f.key.0.is_empty()).then(|| {
            json!({ "ref": "embeddings_key", "kind": "apikey", "value": f.key.0, "label": "Embeddings endpoint key" })
        });
        self.saving = (f.enabled, false);
        self.submitted = cfg;
        match put {
            Some(put) => self
                .vault
                .send(ctx, EngineCall::post("/api/vault/put", put.to_string())),
            None => self.send_config(ctx),
        }
    }

    /// Posts the submitted config (`setEmbeddingsConfig`).
    fn send_config(&mut self, ctx: &AreaCtx<'_>) {
        let mut body = json!({ "config": self.submitted });
        if let Some(yes) = self.asked.take() {
            body["confirmOrigin"] = json!(s(&yes, "origin"));
            body["confirmVaultRef"] = json!(s(&yes, "vaultRef"));
        }
        self.save.send(
            ctx,
            EngineCall::post("/api/embeddings-config", body.to_string()),
        );
    }
}

impl Card for Embeddings {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    fn reopen(&mut self) -> bool {
        self.vault.busy() || self.save.busy()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        let load = self.cfg.poll(ctx).clone();
        let Some(v) = ready(ui, &load) else { return };
        let data = v.get("data").unwrap_or(&Value::Null);
        let cfg = data.get("config").unwrap_or(&Value::Null);
        let active = b(data, "active");
        let form = self.form.get_or_insert_with(|| Form::from_cfg(cfg));
        note_lead(ui);
        let ground = marks(
            "Ground the agent on your own notes with SEMANTIC search. Point at a LOCAL Ollama (offline / air-gap: `http://localhost:11434/v1` · `nomic-embed-text` · dim 768) or a cloud endpoint (OpenAI `text-embedding-3-small` · dim 1536). Off = lexical search only.",
        );
        // The badge reflects the saved config, not the unsaved switch (`c.enabled`).
        let (state, tone) = if active {
            ("active", Tone::Green)
        } else if b(cfg, "enabled") {
            ("needs a key / relaunch", Tone::Amber)
        } else {
            ("off", Tone::Plain)
        };
        note_badge(ui, "search", &ground, state, tone);
        let about = [Span::T(
            "embed ingested knowledge for meaning-based retrieval.",
        )];
        toggle(ui, &mut form.enabled, "Enable semantic search", &about);

        let busy = [self.test.busy(), self.save.busy() || self.vault.busy()];
        let [test, save] = fields(ui, form, busy);
        let mut reindex = false;
        let quiet = look(ui.ctx()).txt_4;
        if active {
            let busy = self.reindex.busy();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
                let label = if busy {
                    "Re-indexing…"
                } else {
                    "Re-index knowledge graphs"
                };
                let again = Button::new(label).icon("refresh").icon_size(13.0);
                reindex = ui.add_enabled(!busy, again).clicked();
                let about = "Rebuild every KG's semantic index from its compiled pages.";
                CAPTION.weight(600.0).line_label(ui, about, quiet);
            });
        }
        CAPTION.weight(600.0).label(
            ui,
            "A local no-auth endpoint applies immediately; a cloud key is vaulted and takes effect on \
             the next launch. Test checks connectivity + fills in the model's dimension. Re-ingest (or \
             re-index) a knowledge graph to build its semantic index.",
            quiet,
        );
        if test {
            self.do_test(ctx);
        }
        if save {
            self.do_save(ctx);
        }
        if reindex {
            self.reindex
                .send(ctx, EngineCall::post("/api/embeddings/reindex", "{}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Form, Secret};

    #[test]
    fn debug_never_prints_the_key() {
        let f = Form {
            key: Secret("sk-live-123".to_owned()),
            ..Form::default()
        };
        let d = format!("{f:?}");
        assert!(
            !d.contains("sk-live-123") && d.contains("<redacted>"),
            "{d}"
        );
    }
}
