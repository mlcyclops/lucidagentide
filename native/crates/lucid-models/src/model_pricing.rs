// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use crate::claude_releases::claude_release_for;
use regex::Regex;
use std::sync::LazyLock;

const BATCH_SUFFIX: &str = ":batch";
const DEFAULT_PRICE: Price = Price {
    in_per_m: 3.0,
    out_per_m: 15.0,
};

const fn p(in_per_m: f64, out_per_m: f64) -> Price {
    Price {
        in_per_m,
        out_per_m,
    }
}

/// The TS table's rows before its Claude release row: a small-tier marker prices a Claude id first.
const BEFORE_CLAUDE_SRC: &[(&str, Price)] = &[
    (r"^apple/", p(0.0, 0.0)),
    (r"nano", p(0.05, 0.40)),
    (r"lite", p(0.10, 0.40)),
    (r"(?-u:\b)mini(?-u:\b)", p(0.25, 2.00)),
];

/// The rows after it. Order-sensitive (first match wins), as in the TS table. `(?-u:\b)` is JS's ASCII `\b`;
/// `[0-9]` is JS's `\d`.
const AFTER_CLAUDE_SRC: &[(&str, Price)] = &[
    (r"haiku", p(0.80, 4.00)),
    (r"flash", p(0.30, 2.50)),
    (r"oss", p(0.10, 0.40)),
    (r"spark", p(0.25, 2.00)),
    (r"fable|mythos", p(10.0, 50.0)),
    (r"opus", p(15.0, 75.0)),
    (r"sonnet", p(3.00, 15.0)),
    (r"(?-u:\b)pro(?-u:\b)", p(1.25, 10.0)),
    (r"(?-u:\b)o[34](?-u:\b)|o3|o4", p(2.00, 8.00)),
    (r"gpt-?6\.[23]-astra", p(8.0, 40.0)),
    (r"gpt-?6(?:\.[0-9]+)?-astra", p(10.0, 50.0)),
    (r"gpt-?6(?:\.[0-9]+)?-sol", p(2.0, 10.0)),
    (r"gpt-?6(?:\.[0-9]+)?-luna", p(0.10, 0.50)),
    (r"gpt-?[0-9]|codex", p(1.25, 10.0)),
    (r"grok-?4[.-][67]((?-u:\b)|[-.])", p(2.0, 6.0)),
    (
        r"gemini-?[0-9]+(?:\.[0-9]+)?-(?:argon|carbon)",
        p(4.0, 20.0),
    ),
    (r"gemini-?[0-9]+(?:\.[0-9]+)?-neon", p(3.0, 15.0)),
    (r"gemini-?[0-9]+(?:\.[0-9]+)?-hydrogen", p(1.5, 7.5)),
    (r"(?-u:\b)ergo-1\.0", p(1.0, 3.0)),
    (r"gemini", p(1.25, 10.0)),
];

type Rows = Vec<(Regex, Price)>;

fn compile(src: &[(&str, Price)]) -> Rows {
    src.iter()
        .map(|(re, pr)| (Regex::new(re).expect("static pattern"), *pr))
        .collect()
}

fn first_match(rows: &Rows, id: &str) -> Option<Price> {
    rows.iter().find(|(re, _)| re.is_match(id)).map(|(_, p)| *p)
}

static BEFORE_CLAUDE: LazyLock<Rows> = LazyLock::new(|| compile(BEFORE_CLAUDE_SRC));
static AFTER_CLAUDE: LazyLock<Rows> = LazyLock::new(|| compile(AFTER_CLAUDE_SRC));

/// USD price per million tokens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price {
    /// Input price per million tokens.
    pub in_per_m: f64,
    /// Output price per million tokens.
    pub out_per_m: f64,
}

/// List price for `model` (case-insensitive); a `:batch` suffix halves the base price, unknown models get the default.
pub fn list_price(model: &str) -> Price {
    let n = model.to_lowercase();
    if let Some(base) = n.strip_suffix(BATCH_SUFFIX) {
        let p = list_price(base);
        return Price {
            in_per_m: p.in_per_m / 2.0,
            out_per_m: p.out_per_m / 2.0,
        };
    }
    first_match(&BEFORE_CLAUDE, &n)
        .or_else(|| claude_release_for(&n).map(|r| p(r.in_per_m, r.out_per_m)))
        .or_else(|| first_match(&AFTER_CLAUDE, &n))
        .unwrap_or(DEFAULT_PRICE)
}

/// An input/output pair, used for both token counts and costs.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TokenCounts {
    /// Input side.
    pub input: Option<f64>,
    /// Output side.
    pub output: Option<f64>,
}

/// One model's usage in the cost ledger.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LedgerModel {
    /// Model id.
    pub model: String,
    /// Tokens used.
    pub tokens: Option<TokenCounts>,
    /// USD spent.
    pub cost: Option<TokenCounts>,
}

/// Ledger-wide totals.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LedgerTotals {
    /// Observed prompt-cache hit rate in `0..=1`.
    pub cache_hit_rate: Option<f64>,
}

/// The parts of the cost ledger pricing reads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LedgerLike {
    /// Per-model usage.
    pub models: Option<Vec<LedgerModel>>,
    /// Totals across models.
    pub totals: Option<LedgerTotals>,
}

/// Where a [`Price`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_enums,
    reason = "closed set mirroring the TS union; tests match it exhaustively"
)]
pub enum PriceSource {
    /// Derived from the ledger's actual spend over tokens.
    Actual,
    /// Taken from the list-price table.
    List,
}

/// Actual price from the ledger when it has positive tokens and cost both ways for `model`, else the list price.
pub fn price_for(model: &str, ledger: Option<&LedgerLike>) -> (Price, PriceSource) {
    let m = ledger
        .and_then(|l| l.models.as_ref())
        .and_then(|ms| ms.iter().find(|x| x.model == model));
    let get =
        |c: Option<&TokenCounts>, f: fn(&TokenCounts) -> Option<f64>| c.and_then(f).unwrap_or(0.0);
    let (ti, to) = (
        get(m.and_then(|m| m.tokens.as_ref()), |t| t.input),
        get(m.and_then(|m| m.tokens.as_ref()), |t| t.output),
    );
    let (ci, co) = (
        get(m.and_then(|m| m.cost.as_ref()), |t| t.input),
        get(m.and_then(|m| m.cost.as_ref()), |t| t.output),
    );
    if ti > 0.0 && to > 0.0 && ci > 0.0 && co > 0.0 {
        return (
            Price {
                in_per_m: (ci / ti) * 1e6,
                out_per_m: (co / to) * 1e6,
            },
            PriceSource::Actual,
        );
    }
    (list_price(model), PriceSource::List)
}

/// The ledger's cache hit rate when it lies in `0..=1`, else 0.35.
pub fn assumed_cache_rate(ledger: Option<&LedgerLike>) -> f64 {
    ledger
        .and_then(|l| l.totals.as_ref())
        .and_then(|t| t.cache_hit_rate)
        .filter(|r| (0.0..=1.0).contains(r))
        .unwrap_or(0.35)
}
