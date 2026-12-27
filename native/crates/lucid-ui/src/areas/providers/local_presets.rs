// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The curated local-model presets (`desktop/renderer/local_presets.ts`, P-LOCAL.4/.5): the
//! catalog, the served-id matcher and the enrichment that gives a typed or discovered model id the
//! preset's context window, reasoning, vision and wire compat. Pure, no IO.

use serde_json::{Map, Value, json};

use lucid_ui_kit::widgets::tip_text::tip_esc;

/// Wire-shape overrides omp cannot auto-detect from a LAN base URL (`LocalModelCompat`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LocalModelCompat {
    /// How "think" is put on the wire.
    pub thinking_format: Option<String>,
    /// Assistant field carrying chain-of-thought.
    pub reasoning_content_field: Option<String>,
    /// Whether the endpoint accepts `reasoning_effort`.
    pub supports_reasoning_effort: Option<bool>,
}

/// One model of a local provider (`LocalModelDef`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LocalModelDef {
    /// The id the endpoint expects.
    pub id: String,
    /// Display label.
    pub name: Option<String>,
    /// Tokens.
    pub context_window: Option<u64>,
    /// Max output tokens.
    pub max_tokens: Option<u64>,
    /// Emits reasoning.
    pub reasoning: Option<bool>,
    /// Accepts images.
    pub vision: Option<bool>,
    /// OpenAI-style tool calling.
    pub supports_tools: Option<bool>,
    /// Wire overrides.
    pub compat: Option<LocalModelCompat>,
}

fn str_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

impl LocalModelDef {
    /// A model with only its id.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    /// Reads a model from engine JSON; missing fields stay `None`.
    pub fn from_json(v: &Value) -> Self {
        Self {
            id: str_of(v, "id").unwrap_or_default(),
            name: str_of(v, "name"),
            context_window: v.get("contextWindow").and_then(Value::as_u64),
            max_tokens: v.get("maxTokens").and_then(Value::as_u64),
            reasoning: v.get("reasoning").and_then(Value::as_bool),
            vision: v.get("vision").and_then(Value::as_bool),
            supports_tools: v.get("supportsTools").and_then(Value::as_bool),
            compat: v
                .get("compat")
                .filter(|c| c.is_object())
                .map(|c| LocalModelCompat {
                    thinking_format: str_of(c, "thinkingFormat"),
                    reasoning_content_field: str_of(c, "reasoningContentField"),
                    supports_reasoning_effort: c
                        .get("supportsReasoningEffort")
                        .and_then(Value::as_bool),
                }),
        }
    }

    /// The engine JSON of this model; `None` fields are left out.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), json!(self.id));
        let mut put = |k: &str, v: Option<Value>| {
            if let Some(v) = v {
                m.insert(k.into(), v);
            }
        };
        put("name", self.name.as_ref().map(|s| json!(s)));
        put("contextWindow", self.context_window.map(|n| json!(n)));
        put("maxTokens", self.max_tokens.map(|n| json!(n)));
        put("reasoning", self.reasoning.map(|b| json!(b)));
        put("vision", self.vision.map(|b| json!(b)));
        put("supportsTools", self.supports_tools.map(|b| json!(b)));
        put(
            "compat",
            self.compat.as_ref().map(|c| {
                let mut o = Map::new();
                if let Some(s) = &c.thinking_format {
                    o.insert("thinkingFormat".into(), json!(s));
                }
                if let Some(s) = &c.reasoning_content_field {
                    o.insert("reasoningContentField".into(), json!(s));
                }
                if let Some(b) = c.supports_reasoning_effort {
                    o.insert("supportsReasoningEffort".into(), json!(b));
                }
                Value::Object(o)
            }),
        );
        Value::Object(m)
    }
}

/// One curated preset (`LocalModelPreset`; the platform fit list is not ported, nothing here reads it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct LocalModelPreset {
    /// The editorial model id.
    pub id: &'static str,
    /// Display name.
    pub name: &'static str,
    /// Family, the chip's prefix.
    pub family: &'static str,
    /// Tokens.
    pub context_window: u64,
    /// Max output tokens.
    pub max_tokens: Option<u64>,
    /// Emits reasoning.
    pub reasoning: bool,
    /// Accepts images.
    pub vision: bool,
    /// Size label, the hub tile's badge.
    pub params: &'static str,
    /// `(thinkingFormat, reasoningContentField, supportsReasoningEffort)`.
    pub compat: Option<(&'static str, &'static str, bool)>,
    /// Editorial note.
    pub note: &'static str,
}

const fn preset(
    id: &'static str,
    name: &'static str,
    family: &'static str,
    context_window: u64,
    params: &'static str,
    note: &'static str,
) -> LocalModelPreset {
    LocalModelPreset {
        id,
        name,
        family,
        context_window,
        max_tokens: None,
        reasoning: false,
        vision: false,
        params,
        compat: None,
        note,
    }
}

const fn reasoning(p: LocalModelPreset) -> LocalModelPreset {
    LocalModelPreset {
        reasoning: true,
        ..p
    }
}

/// `LOCAL_MODEL_PRESETS`, in the same order.
pub const LOCAL_MODEL_PRESETS: [LocalModelPreset; 9] = [
    LocalModelPreset {
        compat: Some(("qwen-chat-template", "reasoning", true)),
        ..reasoning(preset(
            "glm-5.3-flash",
            "GLM-5.3-Flash",
            "GLM",
            524_288,
            "flash MoE",
            "Zhipu GLM served by vLLM. Carries the chat-template thinking wire format that a LAN endpoint cannot advertise.",
        ))
    },
    reasoning(preset(
        "laguna-2.1-poolside",
        "Laguna 2.1 (Poolside)",
        "Poolside",
        262_144,
        "large coder",
        "Poolside's coding model - point at your self-hosted Laguna endpoint.",
    )),
    LocalModelPreset {
        vision: true,
        ..preset(
            "gemma-4",
            "Gemma 4",
            "Gemma",
            131_072,
            "multimodal",
            "Google Gemma - multimodal, efficient, strong open weights.",
        )
    },
    reasoning(preset(
        "qwen3.8",
        "Qwen 3.8",
        "Qwen",
        262_144,
        "large",
        "Alibaba Qwen - strong multilingual + tool use.",
    )),
    reasoning(preset(
        "gpt-oss-120b",
        "gpt-oss 120B",
        "gpt-oss",
        131_072,
        "~120B MoE",
        "OpenAI open-weight 120B - needs the M3 Ultra's large unified memory.",
    )),
    reasoning(preset(
        "deepseek-v3.2",
        "DeepSeek V3.2",
        "DeepSeek",
        131_072,
        "~671B MoE",
        "Large MoE - run a quant that fits your memory budget.",
    )),
    preset(
        "qwen3-coder-30b",
        "Qwen3 Coder 30B",
        "Qwen",
        262_144,
        "~30B",
        "Compact coder - comfortable on the DGX Spark.",
    ),
    preset(
        "llama-3.3-70b-instruct",
        "Llama 3.3 70B",
        "Llama",
        131_072,
        "~70B",
        "Meta Llama - solid general-purpose baseline.",
    ),
    LocalModelPreset {
        max_tokens: Some(131_072),
        ..reasoning(preset(
            "amazon/ergo-1.0",
            "Amazon Ergo 1.0",
            "Amazon",
            1_048_576,
            "hosted via OpenRouter",
            "Runs on OpenRouter, not on your hardware. Set the base URL to https://openrouter.ai/api/v1, tick the public-internet box, paste an OpenRouter key, and name the provider something other than OpenRouter (for example Amazon Ergo) so your built-in OpenRouter login is untouched.",
        ))
    },
];

/// `presetById`.
pub fn preset_by_id(id: &str) -> Option<&'static LocalModelPreset> {
    LOCAL_MODEL_PRESETS.iter().find(|p| p.id == id)
}

const ID_NOISE_TOKENS: [&str; 13] = [
    "latest", "fp8", "fp16", "fp32", "bf16", "int4", "int8", "awq", "gptq", "gguf", "mlx", "4bit",
    "8bit",
];

/// Byte index where the llama.cpp quant tail `[-_.:]q\d+([-_][a-z0-9]+)*$` starts, if any.
fn quant_tail(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    (0..b.len()).find(|&i| {
        if !matches!(b[i], b'-' | b'_' | b'.' | b':') || b.get(i + 1) != Some(&b'q') {
            return false;
        }
        let digits = b[i + 2..].iter().take_while(|c| c.is_ascii_digit()).count();
        let rest = &b[i + 2 + digits..];
        digits > 0
            && rest
                .split(|c| matches!(c, b'-' | b'_'))
                .enumerate()
                .all(|(n, part)| {
                    if n == 0 {
                        part.is_empty()
                    } else {
                        !part.is_empty()
                            && part
                                .iter()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                    }
                })
    })
}

/// `normalizeModelId`: case folded, `org/` prefix, quant tail and noise tokens dropped, separators erased.
pub fn normalize_model_id(id: &str) -> String {
    let lower = id.to_lowercase();
    let last = lower.rsplit('/').next().unwrap_or_default();
    let base = quant_tail(last).map_or(last, |i| &last[..i]);
    let mut tokens: Vec<&str> = base
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|t| !t.is_empty())
        .collect();
    while tokens.len() > 1 && tokens.last().is_some_and(|t| ID_NOISE_TOKENS.contains(t)) {
        tokens.pop();
    }
    tokens.concat()
}

const MIN_PREFIX_KEY: usize = 6;

/// `presetForServedId`: exact id, then normalized key, then the longest prefix overlap either way.
pub fn preset_for_served_id(id: &str) -> Option<&'static LocalModelPreset> {
    if let Some(p) = preset_by_id(id) {
        return Some(p);
    }
    let key = normalize_model_id(id);
    if key.is_empty() {
        return None;
    }
    let mut best = None;
    let mut best_overlap = 0;
    for p in &LOCAL_MODEL_PRESETS {
        let k = normalize_model_id(p.id);
        if k.is_empty() {
            continue;
        }
        if k == key {
            return Some(p);
        }
        let overlap = k.len().min(key.len());
        if overlap < MIN_PREFIX_KEY || overlap <= best_overlap {
            continue;
        }
        if key.starts_with(&k) || k.starts_with(&key) {
            best = Some(p);
            best_overlap = overlap;
        }
    }
    best
}

/// `enrichModelFromCatalog`: the server's window wins; the catalog adds name, reasoning, vision, compat.
pub fn enrich_model_from_catalog(m: &LocalModelDef) -> LocalModelDef {
    let typed_name = m
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let Some(p) = preset_for_served_id(&m.id) else {
        return LocalModelDef {
            name: Some(typed_name.unwrap_or_else(|| m.id.clone())),
            ..m.clone()
        };
    };
    let mut out = LocalModelDef {
        name: Some(typed_name.unwrap_or_else(|| p.name.to_owned())),
        context_window: Some(m.context_window.unwrap_or(p.context_window)),
        ..m.clone()
    };
    if out.max_tokens.is_none() {
        out.max_tokens = p.max_tokens;
    }
    if p.reasoning {
        out.reasoning = Some(true);
    }
    if p.vision {
        out.vision = Some(true);
    }
    if let Some((tf, rcf, effort)) = p.compat {
        out.compat = Some(LocalModelCompat {
            thinking_format: Some(tf.to_owned()),
            reasoning_content_field: Some(rcf.to_owned()),
            supports_reasoning_effort: Some(effort),
        });
    }
    out
}

/// The quick-add strip's label.
pub const CHIPS_LABEL: &str =
    "Quick-add a model (click several to serve them behind one endpoint):";

/// A chip's text: `family · name`.
pub fn preset_chip_label(p: &LocalModelPreset) -> String {
    format!("{} \u{b7} {}", p.family, p.name)
}

/// A chip's tip value: `name|params · reasoning · vision · NK ctx. note`.
pub fn preset_chip_tip(p: &LocalModelPreset) -> String {
    const MI: u64 = 1024 * 1024;
    let ctx = if p.context_window >= MI {
        format!("{}M ctx", (p.context_window + MI / 2) / MI)
    } else {
        format!("{}K ctx", (p.context_window + 512) / 1024)
    };
    let tags = [
        p.params,
        if p.reasoning { "reasoning" } else { "" },
        if p.vision { "vision" } else { "" },
        &ctx,
    ]
    .into_iter()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" \u{b7} ");
    format!(
        "{}|{}. {}",
        tip_esc(p.name),
        tip_esc(&tags),
        tip_esc(p.note)
    )
}
