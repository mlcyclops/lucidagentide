// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Semantic search" card (`secEmbeddings`, `saveEmbeddings`, `testEmbeddings`,
//! `reindexEmbeddings` in `desktop/renderer/app.ts`, ADR-0221): point knowledge RAG at an
//! OpenAI-compatible `/embeddings` endpoint. The engine owns the config (`/api/embeddings-config`)
//! and decides whether an embedder is `active`; the card shows that and sends the form.

use egui::{Color32, ComboBox, Frame, RichText, Stroke, Ui, vec2};
use lucid_ui_kit::theme::Palette;
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, one_line_label, secret_field, text_field,
};
use serde_json::{Value, json};

use super::super::fetch::{Call, Fetch, b, ready, s};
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
}

/// A small status pill (`.abadge`).
pub(super) fn pill(ui: &mut Ui, p: &Palette, text: &str, tone: &str) {
    let c = p.color(tone).unwrap_or(Color32::GRAY);
    Frame::new()
        .stroke(Stroke::new(1.0, c))
        .corner_radius(8)
        .inner_margin(vec2(6.0, 1.0))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).small().color(c)).truncate());
        });
}

/// Base URL, model and dims, auth and key (`.prov-grid`); text fields share one width.
fn fields(ui: &mut Ui, form: &mut Form) {
    let w = (ui.available_width() - 260.0).clamp(140.0, 320.0);
    ui.spacing_mut().text_edit_width = w;
    // A row starts at this height and centers in it: lower than its input, it would run into the next row.
    ui.spacing_mut().interact_size.y = lucid_ui_kit::look::look(ui.ctx()).input.height();
    egui::Grid::new("embGrid")
        .num_columns(2)
        .min_col_width(120.0)
        .spacing(vec2(10.0, 8.0))
        .show(ui, |ui| {
            one_line_label(ui, "Base URL");
            text_field(ui, &mut form.base, "Base URL");
            ui.end_row();
            one_line_label(ui, "Embedding model");
            ui.horizontal(|ui| {
                text_field(ui, &mut form.model, "Embedding model");
                one_line_label(ui, "Dims");
                ui.scope(|ui| {
                    ui.spacing_mut().text_edit_width = 90.0;
                    text_field(ui, &mut form.dim, "Dims");
                });
            });
            ui.end_row();
            one_line_label(ui, "Auth");
            let cur = AUTH.get(form.auth).map_or("", |a| a.1);
            let r = ComboBox::from_id_salt("embAuth")
                .selected_text(cur)
                .width(160.0)
                .show_ui(ui, |ui| {
                    for (i, (_, label)) in AUTH.iter().enumerate() {
                        ui.selectable_value(&mut form.auth, i, *label);
                    }
                });
            ui.ctx()
                .accesskit_node_builder(r.response.id, |n| n.set_label("Embedding auth"));
            ui.end_row();
            one_line_label(ui, "API key");
            let r = secret_field(ui, &mut form.key.0, "Embeddings API key");
            if form.key.0.is_empty() {
                let hint = if form.has_ref {
                    "Key saved - blank keeps it"
                } else {
                    "Stored in the OS vault"
                };
                ui.painter().text(
                    r.rect.left_center() + vec2(lucid_ui_kit::widgets::field_inset(ui), 0.0),
                    egui::Align2::LEFT_CENTER,
                    hint,
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().weak_text_color(),
                );
            }
            ui.end_row();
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
        self.save.send(
            ctx,
            EngineCall::post(
                "/api/embeddings-config",
                json!({ "config": self.submitted }).to_string(),
            ),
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
        ui.spacing_mut().item_spacing.y = 8.0;
        let load = self.cfg.poll(ctx).clone();
        let Some(v) = ready(ui, &load) else { return };
        let data = v.get("data").unwrap_or(&Value::Null);
        let cfg = data.get("config").unwrap_or(&Value::Null);
        let active = b(data, "active");
        let form = self.form.get_or_insert_with(|| Form::from_cfg(cfg));
        let p = ctx.palette();

        ui.label(
            "Ground the agent on your own notes with SEMANTIC search. Point at a LOCAL Ollama \
             (offline / air-gap: http://localhost:11434/v1 · nomic-embed-text · dim 768) or a cloud \
             endpoint (OpenAI text-embedding-3-small · dim 1536). Off = lexical search only.",
        );
        // The pill reflects the SAVED config, not the unsaved checkbox (`c.enabled`).
        if active {
            pill(ui, p, "active", "green");
        } else if b(cfg, "enabled") {
            pill(ui, p, "needs a key / relaunch", "amber");
        } else {
            pill(ui, p, "off", "txt-3");
        }
        ui.checkbox(
            &mut form.enabled,
            RichText::new("Enable semantic search").strong(),
        );
        ui.label(RichText::new("Embed ingested knowledge for meaning-based retrieval.").weak());

        fields(ui, form);

        let (mut test, mut save) = (false, false);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let busy = self.test.busy();
            test = ui
                .add_enabled_ui(!busy, |ui| {
                    button(ui, if busy { "Testing…" } else { "Test" })
                })
                .inner
                .clicked();
            save = ui
                .add_enabled_ui(!self.save.busy() && !self.vault.busy(), |ui| {
                    button(ui, "Save")
                })
                .inner
                .clicked();
        });
        let mut reindex = false;
        if active {
            let busy = self.reindex.busy();
            reindex = ui
                .add_enabled_ui(!busy, |ui| {
                    button(
                        ui,
                        if busy {
                            "Re-indexing…"
                        } else {
                            "Re-index knowledge graphs"
                        },
                    )
                })
                .inner
                .clicked();
            ui.label(
                RichText::new("Rebuild every KG's semantic index from its compiled pages.").weak(),
            );
        }
        ui.label(
            RichText::new(
                "A local no-auth endpoint applies immediately; a cloud key is vaulted and takes effect on \
                 the next launch. Test checks connectivity + fills in the model's dimension. Re-ingest (or \
                 re-index) a knowledge graph to build its semantic index.",
            )
            .weak(),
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
