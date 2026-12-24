// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `asksage` card, the gov gateway card (`secAsksage`, `desktop/renderer/app.ts:6449`): the
//! `ASKSAGE_API_KEY` row from the auth `gateway` group, the base URL with "Save URL", the gov
//! datasets and RAG persona section (lockdown only) and the gateway status note. Also holds the
//! helpers the Models cards share: the engine reply unwrap, the note paragraph and the provider
//! key row (`provCard`'s key part).

use egui::{Ui, vec2};
use lucid_ui_kit::look::look;
use lucid_ui_kit::parts::form::{
    Chip, Span, group_label, note_rich, rich, select as kit_select, toggle,
};
use lucid_ui_kit::parts::{
    Button, ButtonKind, NoteTone, TextInput, Tone, badge, empty_state, section,
};
use lucid_ui_kit::type_scale::CAPTION;
use lucid_ui_kit::widgets::{ToastOpts, ToastTone};
use serde_json::{Value, json};

use super::super::form::{
    bare_row, field_width, icon_btn, marks, note, pick, prov, prov_head, prov_hint, rule,
    trail_width, voice_row,
};
use super::{Card, CardReq};
use crate::areas::ShellEvent;
use crate::areas::providers::ProvidersChanged;
use crate::areas::providers::hub_ui::KEY_NOT_CLEARED;
use crate::areas::settings::fetch::{Call, Fetch, Load, arr, b, not_done, ready, refusal, s};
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

/// `.voice-row` with a select over `(value, label)`. Returns the picked value when it changed.
/// Wrap it in `add_enabled_ui` to disable it (a clamped setting).
pub(super) fn select(
    ui: &mut Ui,
    label: &str,
    current: &str,
    options: &[(&'static str, &'static str)],
) -> Option<&'static str> {
    voice_row(ui, label, |ui, _| {
        let width = ui.available_width();
        pick(ui, label, current, width, options).1
    })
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
    /// Settings was opened again: the typed key goes, a save under way stays. True when there is one.
    pub(super) fn reopen(&mut self) -> bool {
        self.text.clear();
        self.save.busy()
    }

    /// Draws the row for provider `p` (a `ProviderAuth`). The card lands its replies with
    /// [`KeyRow::land`].
    pub(super) fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Value) {
        let env = s(p, "env");
        let set = b(p, "keySet");
        let hint = s(p, "id");
        prov(ui, |ui| {
            prov_head(ui, None, s(p, "name"), &[], |ui| {
                if set {
                    badge(ui, &format!("key ••{}", s(p, "keyLast4")), Tone::Cyan);
                } else {
                    badge(ui, "not set", Tone::Neutral);
                }
            });
            if !env.is_empty() {
                self.key_row(ui, ctx, p, env);
            }
            let links: &[(&str, &str)] = if hint == "typesafe" {
                &[("console.typesafe.ai", "https://console.typesafe.ai/")]
            } else {
                &[]
            };
            if let Some(text) = crate::areas::providers::hub::prov_hint(hint)
                && let Some(url) = prov_hint(ui, &[Span::T(text)], links)
            {
                let _ = ctx.open_external(url);
            }
        });
    }

    /// The masked key box with Save and, once a key is saved, Clear.
    fn key_row(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, p: &Value, env: &str) {
        let set = b(p, "keySet");
        let state = if set {
            format!("saved ••{} - type to replace", s(p, "keyLast4"))
        } else {
            format!("Paste {env}…")
        };
        let buttons: &[(&str, &str)] = if set {
            &[("check", "Save"), ("", "Clear")]
        } else {
            &[("check", "Save")]
        };
        let w = field_width(ui, trail_width(ui, &[buttons]));
        let text = &mut self.text;
        let mut pressed = None;
        let busy = self.save.busy();
        bare_row(
            ui,
            w,
            |ui| ui.add(TextInput::new(text, env).hint(&state).secret().width(w)),
            |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if icon_btn(ui, "check", "Save", ButtonKind::Ok).clicked() {
                        pressed = Some(false);
                    }
                    if set && ui.add(Button::new("Clear")).clicked() {
                        pressed = Some(true);
                    }
                });
            },
        );
        let Some(clear) = pressed else { return };
        let key = if clear { "" } else { self.text.trim() };
        if !clear && key.is_empty() {
            ctx.toast(
                ToastOpts::new("Nothing to save", "Paste a key first.")
                    .tone(ToastTone::Warn)
                    .timeout(2000.0),
            );
            return;
        }
        let body = json!({ "env": env, "key": key }).to_string();
        env.clone_into(&mut self.env);
        self.clearing = clear;
        self.save.send(ctx, EngineCall::post("/api/auth/key", body));
    }

    /// Lands a save or clear, drawn or not; true when one landed.
    pub(super) fn land(&mut self, ctx: &AreaCtx<'_>) -> bool {
        let Some(r) = self.save.poll() else {
            return false;
        };
        let env = &self.env;
        if self.clearing {
            if refusal(&r).is_some() {
                not_done(
                    ctx,
                    &format!("{env} not removed"),
                    KEY_NOT_CLEARED.to_owned(),
                );
            } else {
                self.text.clear();
                ctx.raise(ShellEvent::of(ProvidersChanged::Known));
            }
            return true;
        }
        if r.as_ref().ok().and_then(data).is_some() {
            self.text.clear();
            ctx.raise(ShellEvent::of(ProvidersChanged::Known));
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
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is one thing the card remembers"
)]
struct AskSage {
    cfg: Fetch,
    auth: Fetch,
    datasets: Fetch,
    /// Whether the datasets section is unfolded.
    datasets_open: bool,
    personas: Fetch,
    key: KeyRow,
    base: String,
    base_seeded: bool,
    save_base: Call,
    base_sent: String,
    ds_call: Call,
    /// The datasets as the user picked them, from the first press until the engine tells the same list, and
    /// whether a press came while a save was under way.
    ds_want: Option<Vec<String>>,
    ds_again: bool,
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
            datasets_open: false,
            personas: Fetch::new("/api/asksage/personas"),
            key: KeyRow::default(),
            base: String::new(),
            base_seeded: false,
            save_base: Call::default(),
            base_sent: String::new(),
            ds_call: Call::default(),
            ds_want: None,
            ds_again: false,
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
        if self.key.land(ctx) {
            self.auth.reload(ctx);
            self.cfg.reload(ctx);
            self.account_changed = true;
        }
        // `app.ts:20651`: the provider list is re-read so an enclave box ticked a moment ago counts.
        // A failed read counts as no providers: stricter than the original.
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
        self.land_rag(ctx);
    }

    /// The replies to a dataset or persona pick.
    fn land_rag(&mut self, ctx: &AreaCtx<'_>) {
        if let Some(r) = self.ds_call.poll() {
            if std::mem::take(&mut self.ds_again) {
                self.send_datasets(ctx);
            } else {
                if let Some(why) = refusal(&r) {
                    self.ds_want = None;
                    not_done(ctx, "Datasets not changed", why);
                }
                self.cfg.reload(ctx);
            }
        }
        if let Some(r) = self.persona_call.poll() {
            self.cfg.reload(ctx);
            if let Some(why) = refusal(&r) {
                not_done(ctx, "RAG persona not changed", why);
                return;
            }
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
        }
    }

    /// Saves the picked datasets, one call at a time so that the last list is the one that stays.
    fn send_datasets(&mut self, ctx: &AreaCtx<'_>) {
        if self.ds_call.busy() {
            self.ds_again = true;
            return;
        }
        let body = json!({ "datasets": self.ds_want }).to_string();
        self.ds_call
            .send(ctx, EngineCall::post("/api/asksage", body));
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
        let about = format!("{LOCKDOWN_DETAIL}. Direct providers are hidden in the model picker.");
        let resp = ui
            // Disabled until the organization's policy is known.
            .add_enabled_ui(m.is_some() && !locked && !busy, |ui| {
                toggle(ui, &mut on, LOCKDOWN_LABEL, &[Span::T(&about)])
            })
            .inner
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
        if locked {
            let org = m
                .map(|m| s(m, "orgName"))
                .filter(|o| !o.is_empty())
                .unwrap_or("your organization");
            note_rich(
                ui,
                NoteTone::Plain,
                "shield",
                &[
                    Span::T("Managed by "),
                    Span::B(org),
                    Span::T(" - gov-gateway-only routing is enforced."),
                ],
            );
        }
    }

    #[expect(clippy::too_many_lines, reason = "one section, top to bottom")]
    fn datasets_ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, a: &Value) {
        let l = look(ui.ctx());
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
        let mut sel: Vec<String> = Vec::new();
        for d in arr(a, "datasets").iter().filter_map(Value::as_str) {
            if !sel.iter().any(|x| x == d) {
                sel.push(d.to_owned());
            }
        }
        if let Some(want) = &self.ds_want {
            if self.ds_call.busy() || self.cfg.pending() {
                sel.clone_from(want);
            } else {
                self.ds_want = None;
            }
        }
        let title = "Gov datasets & persona";
        let count = format!("{}/{} selected", sel.len(), list.len());
        let mut open = self.datasets_open;
        section(ui, title, &count, &mut open, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 9.0);
            rich(
                ui,
                &marks(
                    "Pick knowledge bases to ground answers on, then chat with the **AskSage RAG** model.",
                ),
                CAPTION,
                l.txt_4,
            );
            if list.is_empty() {
                empty_state(ui, "No datasets on this account.");
            }
            let mut toggled = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for d in list.iter().filter_map(Value::as_str) {
                    let on = sel.iter().any(|x| x == d);
                    let tip = format!(
                        "Click to {} RAG grounding",
                        if on { "remove from" } else { "use for" }
                    );
                    let name = tidy(d);
                    let mut chip = Chip::new(&l.dataset, &name).selected(on);
                    if on {
                        chip = chip.icon("check", 11.0);
                    }
                    let r = ui.add(chip).on_hover_text(format!("{d}\n{tip}"));
                    if r.clicked() {
                        toggled = Some(d.to_owned());
                    }
                }
            });
            if let Some(d) = toggled {
                if let Some(at) = sel.iter().position(|x| *x == d) {
                    sel.remove(at);
                } else {
                    sel.push(d);
                }
                self.ds_want = Some(sel);
                self.send_datasets(ctx);
            }
            let pid = s(a, "persona");
            let pdesc = personas
                .iter()
                .find(|p| s(p, "id") == pid)
                .map_or("", |p| s(p, "description"));
            let label = |id: &str, desc: &str| {
                let short: String = tidy(desc).chars().take(28).collect();
                if desc.is_empty() {
                    format!("#{id}")
                } else {
                    format!("#{id} · {short}")
                }
            };
            let current = if pid.is_empty() {
                "None".to_owned()
            } else {
                label(pid, pdesc)
            };
            rule(ui);
            let mut chose = None;
            voice_row(ui, "RAG persona", |ui, r| {
                let r = r.clone();
                r.on_hover_text("Applied server-side by AskSage on grounded /query turns (persona id). Unlike the composer persona - which adds scanned, delimited guidance to any model - no text enters your prompt here, so no scan is needed.");
                let width = ui.available_width();
                let resp = kit_select(ui, "ragPersona", width, current, |ui| {
                    group_label(ui, "RAG persona native · /query");
                    if ui
                        .selectable_label(pid.is_empty(), "No persona - plain grounded RAG")
                        .clicked()
                    {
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
            });
            if let Some(id) = chose {
                self.persona_call.send(
                    ctx,
                    EngineCall::post("/api/asksage", json!({ "persona": id }).to_string()),
                );
                self.persona_sent = id;
            }
        });
        self.datasets_open = open;
    }
}

impl Card for AskSage {
    fn background(&mut self, ctx: &AreaCtx<'_>) {
        self.land(ctx);
    }

    fn reopen(&mut self) -> bool {
        self.key.reopen() || self.lp_call.busy() || self.only_call.busy()
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        self.land(ctx);
        // The ASKSAGE_API_KEY row, once the gateway auth group is known (`app.ts:6460`).
        let gw = ready_data(self.auth.poll(ctx))
            .and_then(|a| arr(a, "gateway").first())
            .cloned();
        if let Some(p) = gw {
            self.key.ui(ui, ctx, &p);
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
            note(ui, "The engine did not report the gateway.");
            return;
        };
        if !self.base_seeded {
            s(&a, "base").clone_into(&mut self.base);
            self.base_seeded = true;
        }
        let w = field_width(ui, trail_width(ui, &[&[("check", "Save URL")]]));
        let busy = self.save_base.busy();
        let base = &mut self.base;
        let (_, save) = bare_row(
            ui,
            w,
            |ui| {
                let field = TextInput::new(base, "AskSage base URL").hint(DEFAULT_BASE);
                ui.add(field.width(w))
            },
            |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    icon_btn(ui, "check", "Save URL", ButtonKind::Ok).clicked()
                })
                .inner
            },
        );
        if save {
            self.base.trim().clone_into(&mut self.base_sent);
            let body = json!({ "baseUrl": self.base_sent }).to_string();
            self.save_base
                .send(ctx, EngineCall::post("/api/asksage", body));
        }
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
            note_rich(
                ui,
                NoteTone::Ok,
                "check",
                &marks(
                    "Gov gateway active - AskSage models appear in the picker, with monthly-usage and scanned personas.",
                ),
            );
        } else {
            note(
                ui,
                "Add your `ASKSAGE_API_KEY` above to enable gov models, usage, and personas.",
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
