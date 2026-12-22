// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The `sovereignty` card (`secSovereignty` in `desktop/renderer/app.ts`): "Restricted-origin
//! models". Drawn only when omp's model option lists a China-origin model; those stay hidden
//! until the user types ACKNOWLEDGE. The flag lives in the engine (`/api/china-ack`).

use egui::{Color32, RichText, Ui};
use lucid_ui_kit::widgets::{ToastOpts, ToastTone, button};
use serde_json::{Value, json};

use super::others::ack_gate;
use super::providers::data;
use super::{Card, CardReq};
use crate::areas::settings::fetch::{Call, Fetch, Load, arr, b, s};
use crate::areas::{AreaCtx, EngineCall};

/// Names that mark a China-origin model anywhere in its id.
const PLAIN: [&str; 11] = [
    "deepseek", "kimi", "moonshot", "minimax", "zhipu", "qwen", "ernie", "hunyuan", "doubao",
    "01-ai", "stepfun",
];

/// `isChinaModel` (`desktop/renderer/model_families.ts`), the regex
/// `/deepseek|kimi|moonshot|minimax|(^|[-/])glm(-|\d|\b)|zhipu|qwen|ernie|hunyuan|doubao|(^|[-/])yi-|01-ai|stepfun|(^|\/)step-r?\d/i`.
fn is_china_model(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    if PLAIN.iter().any(|p| v.contains(p)) {
        return true;
    }
    // What follows each `pat` that sits at the string start or after one of `seps`.
    let at_seg = |pat: &str, seps: &[u8]| -> Vec<&str> {
        v.match_indices(pat)
            .filter(|(i, _)| *i == 0 || seps.contains(&v.as_bytes()[i - 1]))
            .map(|(i, _)| &v[i + pat.len()..])
            .collect()
    };
    // `glm` then `-`, a digit, or a word boundary: anything but a letter or `_` (or the end).
    at_seg("glm", b"-/").into_iter().any(|rest| {
        rest.bytes()
            .next()
            .is_none_or(|c| !(c.is_ascii_alphabetic() || c == b'_'))
    }) || !at_seg("yi-", b"-/").is_empty()
        || at_seg("step-", b"/").into_iter().any(|rest| {
            let rest = rest.strip_prefix('r').unwrap_or(rest);
            rest.bytes().next().is_some_and(|c| c.is_ascii_digit())
        })
}

/// How many of omp's model options are China-origin (`state.config` `model` options).
fn china_count(config: &Value) -> usize {
    data(config)
        .and_then(Value::as_array)
        .and_then(|opts| opts.iter().find(|c| s(c, "id") == "model"))
        .map_or(0, |m| {
            arr(m, "options")
                .iter()
                .filter(|o| is_china_model(s(o, "value")))
                .count()
        })
}

/// Creates this card.
pub(in crate::areas::settings) fn create() -> Box<dyn Card> {
    Box::new(Sovereignty {
        config: Fetch::new("/api/config"),
        ack: Fetch::new("/api/china-ack"),
        set: Call::default(),
        typed: String::new(),
        acked: None,
    })
}

#[derive(Debug)]
struct Sovereignty {
    config: Fetch,
    ack: Fetch,
    set: Call,
    typed: String,
    /// The flag from the last set reply, ahead of a reload of `ack`.
    acked: Option<bool>,
}

impl Sovereignty {
    fn count(&self) -> usize {
        match self.config.state() {
            Load::Ready(v) => china_count(v),
            _ => 0,
        }
    }
}

impl Card for Sovereignty {
    fn shown(&mut self, ctx: &AreaCtx<'_>) -> bool {
        self.config.poll(ctx);
        self.count() > 0
    }

    fn ui(&mut self, ui: &mut Ui, ctx: &AreaCtx<'_>, _req: &mut CardReq) {
        if let Some(r) = self.set.poll() {
            let flag = r.map(|v| {
                data(&v)
                    .and_then(|d| d.get("acknowledged"))
                    .and_then(Value::as_bool)
            });
            self.typed.clear();
            // `loadConfig()`: the picker list changes with the flag.
            self.config.reload(ctx);
            if let Ok(Some(now)) = flag {
                self.acked = Some(now);
                ctx.toast(if now {
                    ToastOpts::new(
                        "Restricted-origin models unlocked",
                        "They now appear in the picker. You accepted the data-sovereignty risk.",
                    )
                    .timeout(3600.0)
                } else {
                    ToastOpts::new("Re-locked", "China-origin models are hidden again.")
                        .timeout(2600.0)
                });
            } else {
                // Unknown outcome: claim nothing and ask the engine what the flag is.
                self.acked = None;
                self.ack.reload(ctx);
                let why = flag
                    .err()
                    .unwrap_or_else(|| "The engine did not confirm it.".to_owned());
                ctx.toast(
                    ToastOpts::new("Restricted-origin models not changed", why)
                        .tone(ToastTone::Danger)
                        .timeout(6000.0),
                );
            }
        }
        let pal = ctx.palette();
        let col = |t: &str| pal.color(t).unwrap_or(Color32::GRAY);
        let n = self.count();
        let ack_load = self.ack.poll(ctx).clone();
        // `state.chinaAck` starts false until the engine answers; the original draws the locked card.
        let acked = self.acked.unwrap_or(match &ack_load {
            Load::Ready(v) => data(v).is_some_and(|d| b(d, "acknowledged")),
            _ => false,
        });
        if acked {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{n} China-origin model(s) are unlocked and listed in the picker."
                    ))
                    .color(col("green")),
                );
                if button(ui, "Re-lock").clicked() && !self.set.busy() {
                    self.set.send(
                        ctx,
                        EngineCall::post(
                            "/api/china-ack",
                            json!({ "acknowledge": false }).to_string(),
                        ),
                    );
                }
            });
            return;
        }
        ui.label(
            RichText::new(format!(
                "{n} model(s) from China-based providers (DeepSeek, Kimi/Moonshot, MiniMax, GLM/Zhipu, StepFun) are hidden. They route to servers outside U.S. jurisdiction with no U.S. data sovereignty; review each provider's privacy policy before use."
            ))
            .color(col("red")),
        );
        ui.add_space(6.0);
        if ack_gate(ui, &mut self.typed, "Type ACKNOWLEDGE to unlock", "Unlock") && !self.set.busy()
        {
            self.set.send(
                ctx,
                EngineCall::post("/api/china-ack", json!({ "acknowledge": true }).to_string()),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_china_model;

    /// Golden values from `native/fixtures/lucid-ui/settings/providers/gen.ts` (the TS regex).
    const GOLDEN: &[(&str, bool)] =
        include!("../../../../../../fixtures/lucid-ui/settings/providers/china.golden");

    #[test]
    fn china_model_matches_the_ts_regex() {
        for (v, want) in GOLDEN {
            assert_eq!(is_china_model(v), *want, "{v}");
        }
    }
}
