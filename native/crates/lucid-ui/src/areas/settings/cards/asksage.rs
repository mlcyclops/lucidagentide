// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `asksage` card, the gov gateway card (`secAsksage`, `desktop/renderer/app.ts:6449`): the
//! `ASKSAGE_API_KEY` row from the auth `gateway` group, the base URL with "Save URL", the gov
//! datasets and RAG persona section (lockdown only) and the gateway status note. Also holds the
//! helpers the Models cards share: the engine reply unwrap, the note paragraph and the provider
//! key row (`provCard`'s key part).

use egui::{Color32, ComboBox, RichText, Ui};
use lucid_ui_kit::widgets::{
    ToastOpts, ToastTone, button, one_line_label, secret_field, text_field,
};
use serde_json::{Value, json};

use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, Load, arr, b, ready, s};
use crate::areas::{AreaCtx, EngineCall};

/// `KEY_NOT_SAVED` (`app.ts:6426`).
const KEY_NOT_SAVED: &str = "The OS vault could not store it, so nothing was saved. Check that you \
                             are signed in to this account's keychain, then try again.";

/// `LOCKDOWN_LABEL` and `LOCKDOWN_DETAIL` (`desktop/lockdown_route.ts:27`).
/// The base URL field's placeholder, the gov default (`desktop/asksage.ts:19`).
const DEFAULT_BASE: &str = "https://api.civ.asksage.ai/server";
const LOCKDOWN_LABEL: &str = "CUI lockdown";
const LOCKDOWN_DETAIL: &str = "Only AskSage (CUI-authorized) and local DGX enclave services";
const LOCKDOWN_TIP: &str = "Turns, voice and agent web access may only reach AskSage (CUI-authorized) \
or a local DGX enclave service (a Local Provider marked as a DGX enclave host). Cloud voice is refused. \
Public downloads that carry no user content (model weights, packages) are not blocked: the \
supply-chain pipeline governs them.";

/// `lockdownToggleDecision` (`lockdown_route.ts:73`) for turning lockdown on: `None` when allowed,
/// else the refusal. `providers` is the `/api/local-providers` list; only entries with
/// `enabled === true && enclave === true` and a non-empty `ompProvider` count, and none count under
/// the org-managed lock.
pub(super) fn lockdown_refusal(
    asksage: Option<&Value>,
    providers: &[Value],
    managed: Option<&Value>,
) -> Option<&'static str> {
    let asksage_configured = asksage.is_some_and(|a| b(a, "configured"));
    let managed_locked = managed.is_some_and(|m| b(m, "asksageOnly"));
    let enclave = !managed_locked
        && providers.iter().any(|p| {
            p.get("enabled") == Some(&Value::Bool(true))
                && p.get("enclave") == Some(&Value::Bool(true))
                && !s(p, "ompProvider").is_empty()
        });
    if asksage_configured || enclave {
        return None;
    }
    Some(if managed_locked {
        "Your organization's lockdown is AskSage-only: add your AskSage API key (AskSage gov gateway card). DGX enclave Local Providers do not satisfy an org-managed lock."
    } else {
        "CUI lockdown needs an allowed model route first: add your AskSage API key (AskSage gov gateway card), or mark an enabled Local Provider as a DGX enclave host. Without one every turn would be refused."
    })
}

/// Bumped (in the egui context's temp data, so per Settings area) when a gateway key save or
/// clear lands, so the quota strip (its own card) reads the gateway config and tokens again, as
/// `app.ts:20634` `loadConfig()` + `loadAsksage()` do.
fn key_gen_id() -> egui::Id {
    egui::Id::unique("lucid-settings-asksage-key-gen")
}

/// The current key generation.
pub(super) fn asksage_key_gen(ctx: &egui::Context) -> u64 {
    ctx.data(|d| d.get_temp::<u64>(key_gen_id())).unwrap_or(0)
}

/// Width every text field and select in the Models cards shares (stacked fields line up).
pub(super) fn field_width(ui: &Ui) -> f32 {
    (ui.available_width() - 150.0).clamp(160.0, 420.0)
}

/// The `data` of an engine reply `{ ok, data }` (what `bridge.ts` `getData`/`post` keep): `None`
/// for `ok: false`, a missing body or `data: null`.
pub(super) fn data(v: &Value) -> Option<&Value> {
    if v.get("ok").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    v.get("data").filter(|d| !d.is_null())
}

/// A fetch's `data` once ready (`None` while loading, failed or null).
pub(super) fn ready_data(load: &Load) -> Option<&Value> {
    match load {
        Load::Ready(v) => data(v),
        Load::Idle | Load::Loading | Load::Failed(_) => None,
    }
}

/// The tone of a `.set-note`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    /// Plain.
    Info,
    /// `.ok`.
    Ok,
    /// `.warn`.
    Warn,
    /// `.danger`.
    Danger,
}

/// A `.set-note`: a wrapping paragraph, tinted by tone.
pub(super) fn note(ui: &mut Ui, ctx: &AreaCtx<'_>, tone: Tone, text: &str) {
    let tok = match tone {
        Tone::Info => "",
        Tone::Ok => "green-txt",
        Tone::Warn => "amber-txt",
        Tone::Danger => "red-txt",
    };
    let color = ctx
        .palette()
        .color(tok)
        .unwrap_or_else(|| ui.visuals().text_color());
    ui.label(RichText::new(text).color(color));
}

/// A theme color by token.
pub(super) fn tok(ctx: &AreaCtx<'_>, name: &str, fallback: Color32) -> Color32 {
    ctx.palette().color(name).unwrap_or(fallback)
}

/// A labeled select: a one-line label, then the combo. Returns the picked value when it changed.
/// Wrap it in `add_enabled_ui` to disable it (a clamped setting).
pub(super) fn select(
    ui: &mut Ui,
    label: &str,
    current: &str,
    options: &[(&'static str, &'static str)],
) -> Option<&'static str> {
    let mut picked = None;
    one_line_label(ui, label);
    let width = field_width(ui);
    let shown = options
        .iter()
        .find(|(v, _)| *v == current)
        .map_or(current, |(_, t)| *t);
    let resp = ComboBox::from_id_salt(label)
        .width(width)
        .truncate()
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (v, t) in options {
                if ui.selectable_label(*v == current, *t).clicked() && *v != current {
                    picked = Some(*v);
                }
            }
        });
    ui.ctx()
        .accesskit_node_builder(resp.response.id, |n| n.set_label(label));
    picked
}

/// The key part of a provider row (`provCard`, `app.ts:5059`): name, saved state, the masked
/// key box, Save and (when a key is saved) Clear. Posts `/api/auth/key` (`dev.ts:6211`).
#[derive(Default)]
pub(super) struct KeyRow {
    text: String,
    save: Call,
    /// Whether the call in flight is a Clear (no toast, `app.ts:20962`).
    clearing: bool,
    env: String,
}

/// Never prints the typed key.
impl std::fmt::Debug for KeyRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyRow")
            .field(
                "text",
                &if self.text.is_empty() {
                    ""
                } else {
                    "<redacted>"
                },
            )
            .field("busy", &self.save.busy())
            .field("clearing", &self.clearing)
            .field("env", &self.env)
            .finish()
    }
}

impl KeyRow {
    /// Draws the row for provider `p` (a `ProviderAuth`). Returns true when a save or clear
    /// landed, so the card reloads what depends on the key (`renderSettings`).
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Value) -> bool {
        let landed = self.land(ctx);
        ui.add(egui::Label::new(RichText::new(s(p, "name")).strong()).truncate());
        let env = s(p, "env");
        if env.is_empty() {
            return landed;
        }
        let set = b(p, "keySet");
        let state = if set {
            format!("saved ••{} - type to replace", s(p, "keyLast4"))
        } else {
            format!("Paste {env}…")
        };
        ui.add(egui::Label::new(RichText::new(state).weak()).truncate());
        ui.horizontal(|ui| {
            ui.spacing_mut().text_edit_width = field_width(ui);
            secret_field(ui, &mut self.text, env);
            ui.add_enabled_ui(!self.save.busy(), |ui| {
                if button(ui, "Save").clicked() {
                    let key = self.text.trim();
                    if key.is_empty() {
                        ctx.toast(
                            ToastOpts::new("Nothing to save", "Paste a key first.")
                                .tone(ToastTone::Warn)
                                .timeout(2000.0),
                        );
                    } else {
                        env.clone_into(&mut self.env);
                        self.clearing = false;
                        self.save.send(
                            ctx,
                            EngineCall::post(
                                "/api/auth/key",
                                json!({ "env": env, "key": key }).to_string(),
                            ),
                        );
                    }
                }
                if set && button(ui, "Clear").clicked() {
                    env.clone_into(&mut self.env);
                    self.clearing = true;
                    self.save.send(
                        ctx,
                        EngineCall::post(
                            "/api/auth/key",
                            json!({ "env": env, "key": "" }).to_string(),
                        ),
                    );
                }
            });
        });
        landed
    }

    fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let Some(r) = self.save.poll() else {
            return false;
        };
        if self.clearing {
            self.text.clear();
            return true;
        }
        let env = &self.env;
        if r.as_ref().ok().and_then(data).is_some() {
            self.text.clear();
            ctx.toast(
                ToastOpts::new(
                    format!("{env} saved"),
                    "Stored on this machine and passed to omp. New turns use it.",
                )
                .timeout(2800.0),
            );
        } else {
            ctx.toast(
                ToastOpts::new(format!("{env} not saved"), KEY_NOT_SAVED)
                    .tone(ToastTone::Danger)
                    .timeout(6000.0),
            );
        }
        true
    }
}

/// `datasetsSection`'s `tidy`: `user_custom_<n>_<name>_content` to `<name>`, `_`/`-` runs to a
/// space, trimmed.
pub(super) fn tidy(d: &str) -> String {
    let mut t = d;
    if let Some(rest) = t.strip_prefix("user_custom_") {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with('_') {
            t = &rest[digits + 1..];
        }
    }
    let t = t.strip_suffix("_content").unwrap_or(t);
    let mut out = String::with_capacity(t.len());
    let mut run = false;
    for c in t.chars() {
        if c == '_' || c == '-' {
            if !run {
                out.push(' ');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    out.trim().to_owned()
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(AskSage::default())
}

#[derive(Debug)]
struct AskSage {
    cfg: Fetch,
    auth: Fetch,
    datasets: Fetch,
    personas: Fetch,
    key: KeyRow,
    base: String,
    base_seeded: bool,
    save_base: Call,
    base_sent: String,
    ds_call: Call,
    persona_call: Call,
    persona_sent: String,
    managed: Fetch,
    /// The fresh local providers read before turning lockdown on.
    lp_call: Call,
    only_call: Call,
    only_sent: bool,
    /// The gateway address or key changed: the account's lists must be read again.
    account_changed: bool,
}

impl Default for AskSage {
    fn default() -> Self {
        Self {
            cfg: Fetch::new("/api/asksage"),
            auth: Fetch::new("/api/auth"),
            datasets: Fetch::new("/api/asksage/datasets"),
            personas: Fetch::new("/api/asksage/personas"),
            key: KeyRow::default(),
            base: String::new(),
            base_seeded: false,
            save_base: Call::default(),
            base_sent: String::new(),
            ds_call: Call::default(),
            persona_call: Call::default(),
            persona_sent: String::new(),
            managed: Fetch::new("/api/managed"),
            lp_call: Call::default(),
            only_call: Call::default(),
            only_sent: false,
            account_changed: false,
        }
    }
}

impl AskSage {
    fn land(&mut self, ctx: &AreaCtx<'_>) {
        // `app.ts:20651`: the provider list is re-read so an enclave box ticked a moment ago counts.
        // A failed read counts as no providers: stricter than the original, which falls back to
        // its cached list.
        if let Some(r) = self.lp_call.poll() {
            let providers = r
                .ok()
                .as_ref()
                .and_then(data)
                .map(|d| arr(d, "providers").to_vec())
                .unwrap_or_default();
            let cfg = ready_data(self.cfg.state());
            let managed = ready_data(self.managed.state());
            match lockdown_refusal(cfg, &providers, managed) {
                Some(why) => ctx.toast(
                    ToastOpts::new(format!("{LOCKDOWN_LABEL} needs an allowed route"), why)
                        .tone(ToastTone::Warn)
                        .timeout(6000.0),
                ),
                None => self.send_only(ctx, &Value::Bool(true)),
            }
        }
        // The original announces ON/off whatever the reply was (`app.ts:20671`). A message that
        // says cloud providers are refused must be true, so only a confirming reply announces it.
        if let Some(r) = self.only_call.poll() {
            let confirmed = r
                .as_ref()
                .ok()
                .and_then(data)
                .and_then(|d| d.get("only"))
                .and_then(Value::as_bool)
                == Some(self.only_sent);
            let (title, desc) = if !confirmed {
                (
                    format!("{LOCKDOWN_LABEL} not changed"),
                    r.err()
                        .unwrap_or_else(|| "The engine did not confirm it.".to_owned()),
                )
            } else if self.only_sent {
                (
                    format!("{LOCKDOWN_LABEL} ON"),
                    format!("{LOCKDOWN_DETAIL}. Cloud voice and direct providers are refused."),
                )
            } else {
                (
                    format!("{LOCKDOWN_LABEL} off"),
                    "Direct providers are selectable again.".to_owned(),
                )
            };
            let toast = ToastOpts::new(title, desc);
            ctx.toast(if confirmed {
                toast.timeout(2800.0)
            } else {
                toast.tone(ToastTone::Danger).timeout(6000.0)
            });
            self.cfg.reload(ctx);
        }
        if let Some(r) = self.save_base.poll() {
            // The field takes the address from the reply: `cfg` keeps the old one until its
            // reload lands.
            if let Some(d) = r.as_ref().ok().and_then(data) {
                s(d, "base").clone_into(&mut self.base);
                let desc = if self.base_sent.is_empty() {
                    "Reset to the default gov endpoint."
                } else {
                    self.base_sent.as_str()
                };
                ctx.toast(ToastOpts::new("AskSage base URL saved", desc).timeout(2600.0));
                self.account_changed = true;
            } else {
                let why = r
                    .err()
                    .unwrap_or_else(|| "The engine did not confirm it.".to_owned());
                ctx.toast(
                    ToastOpts::new("AskSage base URL not saved", why)
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                );
            }
            self.cfg.reload(ctx);
        }
        if self.ds_call.poll().is_some() {
            self.cfg.reload(ctx);
        }
        if self.persona_call.poll().is_some() {
            let (title, desc) = if self.persona_sent.is_empty() {
                (
                    "RAG persona cleared".to_owned(),
                    "Grounded queries run without a persona.",
                )
            } else {
                (
                    format!("RAG persona #{}", self.persona_sent),
                    "AskSage applies it server-side on grounded /query (RAG) turns.",
                )
            };
            ctx.toast(ToastOpts::new(title, desc).timeout(2600.0));
            self.cfg.reload(ctx);
        }
    }

    fn send_only(&mut self, ctx: &AreaCtx<'_>, only: &Value) {
        self.only_sent = only == &Value::Bool(true);
        self.only_call.send(
            ctx,
            EngineCall::post("/api/asksage", json!({ "only": only }).to_string()),
        );
    }

    /// The lockdown toggle (`app.ts:6464`, handler `:20644`). Org-locked routing shows it on and
    /// disabled with "Managed by <org>".
    fn lockdown_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, a: &Value, m: Option<&Value>) {
        let only = b(a, "only");
        let locked = m
            .and_then(|m| m.get("locks"))
            .is_some_and(|l| b(l, "models"));
        let busy = self.lp_call.busy() || self.only_call.busy();
        let mut on = if busy {
            self.only_sent || locked
        } else {
            locked || only
        };
        let resp = ui
            .add_enabled(
                // Disabled until the organization's policy is known.
                m.is_some() && !locked && !busy,
                egui::Checkbox::new(&mut on, LOCKDOWN_LABEL),
            )
            .on_hover_text(LOCKDOWN_TIP);
        if resp.changed() {
            if on {
                self.only_sent = true;
                self.lp_call
                    .send(ctx, EngineCall::get("/api/local-providers"));
            } else {
                self.send_only(ctx, &Value::Bool(false));
            }
        }
        ui.label(format!(
            "{LOCKDOWN_DETAIL}. Direct providers are hidden in the model picker."
        ));
        if locked {
            let org = m
                .map(|m| s(m, "orgName"))
                .filter(|o| !o.is_empty())
                .unwrap_or("your organization");
            note(
                ui,
                ctx,
                Tone::Info,
                &format!("Managed by {org} - gov-gateway-only routing is enforced."),
            );
        }
    }

    fn datasets_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, a: &Value) {
        let Some(list) = ready_data(self.datasets.poll(ctx))
            .and_then(Value::as_array)
            .cloned()
        else {
            return; // `datasetsSection(null)` draws nothing
        };
        let personas = ready_data(self.personas.poll(ctx))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        // Kept in the engine's order: it restarts omp when the joined list changes (`dev.ts:6384`).
        let mut sel: Vec<&str> = Vec::new();
        for d in arr(a, "datasets").iter().filter_map(Value::as_str) {
            if !sel.contains(&d) {
                sel.push(d);
            }
        }
        egui::CollapsingHeader::new(format!("Gov datasets & persona  {}/{} selected", sel.len(), list.len()))
            .id_salt("set.datasets")
            .show(ui, |ui| {
                ui.label("Pick knowledge bases to ground answers on, then chat with the AskSage RAG model.");
                if list.is_empty() {
                    ui.label(RichText::new("No datasets on this account.").weak());
                }
                let mut toggled = None;
                ui.horizontal_wrapped(|ui| {
                    for d in list.iter().filter_map(Value::as_str) {
                        let on = sel.contains(&d);
                        let tip = format!("Click to {} RAG grounding", if on { "remove from" } else { "use for" });
                        let r = ui.selectable_label(on, tidy(d)).on_hover_text(format!("{d}\n{tip}"));
                        if r.clicked() {
                            toggled = Some(d.to_owned());
                        }
                    }
                });
                if let Some(d) = toggled {
                    let mut next: Vec<&str> = sel.iter().copied().filter(|x| *x != d).collect();
                    if !sel.contains(&d.as_str()) {
                        next.push(&d);
                    }
                    self.ds_call
                        .send(ctx, EngineCall::post("/api/asksage", json!({ "datasets": next }).to_string()));
                }
                let pid = s(a, "persona");
                let pdesc = personas
                    .iter()
                    .find(|p| s(p, "id") == pid)
                    .map_or("", |p| s(p, "description"));
                let label = |id: &str, desc: &str| {
                    let short: String = tidy(desc).chars().take(28).collect();
                    if desc.is_empty() { format!("#{id}") } else { format!("#{id} · {short}") }
                };
                let current = if pid.is_empty() { "None".to_owned() } else { label(pid, pdesc) };
                one_line_label(ui, "RAG persona")
                    .on_hover_text("Applied server-side by AskSage on grounded /query turns (persona id). Unlike the composer persona - which adds scanned, delimited guidance to any model - no text enters your prompt here, so no scan is needed.");
                let mut chose = None;
                let resp = ComboBox::from_id_salt("ragPersona")
                    .width(field_width(ui))
                    .truncate()
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        ui.label(RichText::new("RAG persona native · /query").weak());
                        if ui.selectable_label(pid.is_empty(), "No persona - plain grounded RAG").clicked() {
                            chose = Some(String::new());
                        }
                        for p in &personas {
                            let id = s(p, "id");
                            if ui
                                .selectable_label(id == pid, label(id, s(p, "description")))
                                .clicked()
                            {
                                chose = Some(id.to_owned());
                            }
                        }
                    });
                ui.ctx()
                    .accesskit_node_builder(resp.response.id, |n| n.set_label("RAG persona"));
                if let Some(id) = chose {
                    self.persona_call
                        .send(ctx, EngineCall::post("/api/asksage", json!({ "persona": id }).to_string()));
                    self.persona_sent = id;
                }
            });
    }
}

impl Card for AskSage {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    fn reopen(&mut self) -> bool {
        self.lp_call.busy() || self.only_call.busy()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        // The ASKSAGE_API_KEY row, once the gateway auth group is known (`app.ts:6460`).
        let gw = ready_data(self.auth.poll(ctx))
            .and_then(|a| arr(a, "gateway").first())
            .cloned();
        if let Some(p) = gw
            && self.key.ui(ui, ctx, &p)
        {
            self.auth.reload(ctx);
            self.cfg.reload(ctx);
            self.account_changed = true;
        }
        if std::mem::take(&mut self.account_changed) {
            self.datasets = Fetch::new("/api/asksage/datasets");
            self.personas = Fetch::new("/api/asksage/personas");
            ui.ctx()
                .data_mut(|d| *d.get_temp_mut_or_default::<u64>(key_gen_id()) += 1);
        }
        let Some(a) = ready(ui, self.cfg.poll(ctx)).cloned() else {
            return;
        };
        let Some(a) = data(&a).cloned() else {
            ui.label(RichText::new("The engine did not report the gateway.").weak());
            return;
        };
        if !self.base_seeded {
            s(&a, "base").clone_into(&mut self.base);
            self.base_seeded = true;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().text_edit_width = field_width(ui);
            text_field(ui, &mut self.base, "AskSage base URL");
            if self.base.trim().is_empty() {
                // The placeholder (the kit field has none yet).
                ui.label(RichText::new(DEFAULT_BASE).weak());
            }
            ui.add_enabled_ui(!self.save_base.busy(), |ui| {
                if button(ui, "Save URL").clicked() {
                    self.base.trim().clone_into(&mut self.base_sent);
                    self.save_base.send(
                        ctx,
                        EngineCall::post(
                            "/api/asksage",
                            json!({ "baseUrl": self.base_sent }).to_string(),
                        ),
                    );
                }
            });
        });
        let m = ready_data(self.managed.poll(ctx)).cloned();
        self.lockdown_ui(ui, ctx, &a, m.as_ref());
        let locked = m
            .as_ref()
            .and_then(|m| m.get("locks"))
            .is_some_and(|l| b(l, "models"));
        if (locked || b(&a, "only")) && b(&a, "configured") {
            self.datasets_ui(ui, ctx, &a);
        }
        if b(&a, "configured") {
            note(
                ui,
                ctx,
                Tone::Ok,
                "Gov gateway active - AskSage models appear in the picker, with monthly-usage and scanned personas.",
            );
        } else {
            note(
                ui,
                ctx,
                Tone::Info,
                "Add your ASKSAGE_API_KEY above to enable gov models, usage, and personas.",
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{lockdown_refusal, tidy};
    use serde_json::json;

    #[test]
    fn lockdown_needs_asksage_or_an_enclave() {
        let enclave = [json!({ "enabled": true, "enclave": true, "ompProvider": "lucid-lp-dgx" })];
        let half = [json!({ "enabled": true, "enclave": "true", "ompProvider": "x" })];
        let on = json!({ "configured": true });
        let off = json!({ "configured": false });
        let org = json!({ "asksageOnly": true });
        assert_eq!(lockdown_refusal(Some(&on), &[], None), None);
        assert_eq!(lockdown_refusal(Some(&off), &enclave, None), None);
        assert!(
            lockdown_refusal(Some(&off), &half, None)
                .is_some_and(|r| r.starts_with("CUI lockdown needs"))
        );
        assert!(
            lockdown_refusal(None, &enclave, Some(&org))
                .is_some_and(|r| r.starts_with("Your organization"))
        );
        assert_eq!(lockdown_refusal(Some(&on), &[], Some(&org)), None);
    }

    #[test]
    fn debug_redacts_the_typed_key() {
        let k = super::KeyRow {
            text: "sk-gov-SECRETVALUE".to_owned(),
            ..super::KeyRow::default()
        };
        let shown = format!("{k:?}");
        assert!(!shown.contains("SECRETVALUE"), "{shown}");
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn tidy_matches_the_regexes() {
        assert_eq!(tidy("user_custom_12_fed_regs_content"), "fed regs");
        assert_eq!(tidy("user_custom__x"), "user custom x");
        assert_eq!(tidy("__a--b__"), "a b");
        assert_eq!(tidy("plain"), "plain");
    }
}
