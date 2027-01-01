// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Per-turn judgment trace view model (`judgment_trace_view.ts` + the view helpers of
//! `harness/judgment/trace.ts`, P-JEV.2/5/7). Pure text and numbers; the egui window draws them.

use lucid_base::number::to_fixed;
use std::fmt::Write as _;

use lucid_ui_kit::widgets::format::fmt_num;

use super::jsnum::js_round;

/// Which judge class answered.
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JudgmentBackend {
    /// Jev (api.typesafe.ai).
    Typesafe,
    /// Keyword bridge (chat or local model).
    Text,
}

/// A traced question.
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
#[derive(Clone, Debug, PartialEq)]
pub enum TraceQuestion {
    /// Pick one option; criteria in option order.
    Choice {
        /// Prompt.
        instructions: String,
        /// Option label and optional description.
        criteria: Vec<(String, Option<String>)>,
    },
    /// Yes/no probability.
    Noul {
        /// Prompt.
        instructions: String,
    },
    /// Score over ordered levels.
    Score {
        /// Prompt.
        instructions: String,
        /// Level names.
        criteria: Vec<String>,
    },
}

impl TraceQuestion {
    /// The prompt text.
    #[must_use]
    pub fn instructions(&self) -> &str {
        match self {
            Self::Choice { instructions, .. }
            | Self::Noul { instructions }
            | Self::Score { instructions, .. } => instructions,
        }
    }

    /// Type tag shown next to the id ("yes/no" for noul).
    #[must_use]
    pub fn type_label(&self) -> &'static str {
        match self {
            Self::Choice { .. } => "choice",
            Self::Noul { .. } => "yes/no",
            Self::Score { .. } => "score",
        }
    }
}

/// A traced answer. Probability maps keep wire order.
// Quirk not reproduced: JS objects enumerate integer-like keys first; callers pass wire order.
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
#[derive(Clone, Debug, PartialEq)]
pub enum TraceAnswer {
    /// Chosen option.
    Choice {
        /// Choice.
        choice: String,
        /// Per-option probability.
        probabilities: Vec<(String, f64)>,
        /// Confidence 0..1.
        confidence: f64,
    },
    /// Yes probability.
    Noul {
        /// P(yes).
        noul: f64,
    },
    /// Score.
    Score {
        /// Score (level index scale).
        score: f64,
        /// Per-level probability, keyed by index string.
        probabilities: Vec<(String, f64)>,
        /// Confidence 0..1.
        confidence: f64,
    },
}

/// Token usage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    /// Input tokens.
    pub input: f64,
    /// Output tokens.
    pub output: f64,
}

/// One judgment call.
#[derive(Clone, Debug, PartialEq)]
pub struct JudgmentReport {
    /// Which judge class.
    pub backend: JudgmentBackend,
    /// Judge label.
    pub label: String,
    /// Provider.
    pub provider: Option<String>,
    /// Model.
    pub model: Option<String>,
    /// Latency.
    pub ms: f64,
    /// State preview.
    pub state: String,
    /// Full state length.
    pub state_chars: f64,
    /// Preview was capped.
    pub state_truncated: bool,
    /// Questions by id, in order.
    pub questions: Vec<(String, TraceQuestion)>,
    /// Answers by id; `None` when the call threw.
    pub answers: Option<Vec<(String, TraceAnswer)>>,
    /// Error text.
    pub error: Option<String>,
    /// Usage.
    pub usage: Option<Usage>,
}

impl JudgmentReport {
    /// The answer to question `id`.
    #[must_use]
    pub fn answer(&self, id: &str) -> Option<&TraceAnswer> {
        self.answers
            .as_ref()?
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, a)| a)
    }
}

/// Header text while waiting for the first report.
pub const JUDGING: &str = "Judging\u{2026}";
/// Table column headers.
pub const TABLE_HEADERS: [&str; 3] = ["Question", "Answer", "Confidence"];
/// Shown when a report has no displayable questions.
pub const NO_QUESTIONS: &str = "No displayable questions in this request.";
/// Hover text (title|body) on a window that only holds the chat model's effort pick.
pub const EFFORT_ONLY_TIP: &str = "No judge model|Your Judgment backend is None, so no judge model is asked. With Thinking: Auto, omp still picks a thinking effort for each turn, and your chat model makes that pick itself (a few tokens). Set Thinking to a fixed level to skip it.";
/// Why a configured Jev sat idle.
pub const JEV_IDLE_REASON: &str = "Nothing asked for a judgment: no auto-thinking effort rating, no unexpected-stop check, and no judge() call from the agent this turn.";
/// Idle note tip title.
pub const JEV_IDLE_TITLE: &str = "Jev not consulted";
/// Idle note text.
pub const JEV_IDLE_LABEL: &str = "Jev not consulted this turn";

/// Which omp feature asked, inferred from question ids.
#[must_use]
pub fn judgment_purpose(questions: &[(String, TraceQuestion)]) -> &'static str {
    let is_file = |id: &str| {
        id.strip_prefix("file")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    };
    match questions {
        [(id, _)] if id == "bucket" || id == "level" => "Auto-thinking effort",
        [(id, _)] if id == "stopped" => "Unexpected-stop check",
        [_, ..]
            if questions
                .iter()
                .all(|(id, _)| id == "matches" || is_file(id)) =>
        {
            "Git AI staging"
        }
        _ => "Agent judge() call",
    }
}

/// Level a successful auto-thinking effort pick chose.
#[must_use]
pub fn effort_pick(r: &JudgmentReport) -> Option<&str> {
    if r.error.is_some() || judgment_purpose(&r.questions) != "Auto-thinking effort" {
        return None;
    }
    match r.answer(&r.questions.first()?.0)? {
        TraceAnswer::Choice { choice, .. } => Some(choice),
        _ => None,
    }
}

/// At least one report was answered by Jev.
#[must_use]
pub fn jev_consulted(reports: &[JudgmentReport]) -> bool {
    reports
        .iter()
        .any(|r| r.backend == JudgmentBackend::Typesafe && r.error.is_none())
}

/// Backend label: Jev by model, else provider/model, else the judge label.
#[must_use]
pub fn backend_label(r: &JudgmentReport) -> String {
    match (r.backend, &r.provider, &r.model) {
        (JudgmentBackend::Typesafe, _, m) => format!("Jev ({})", m.as_deref().unwrap_or(&r.label)),
        // TS `provider && model`: an empty string is missing too.
        (JudgmentBackend::Text, Some(p), Some(m)) if !p.is_empty() && !m.is_empty() => {
            format!("{p}/{m}")
        }
        _ => r.label.clone(),
    }
}

/// One probability bar.
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    /// Label.
    pub label: String,
    /// Probability 0..1.
    pub p: f64,
}

/// Headline + bars for one answer.
#[derive(Clone, Debug, PartialEq)]
pub struct AnswerSummary {
    /// Headline.
    pub headline: String,
    /// Bars (empty for noul).
    pub bars: Vec<Bar>,
    /// Confidence.
    pub confidence: Option<f64>,
}

/// Percent as the view prints it: `Math.round(p * 100)`.
#[must_use]
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a percentage"
)]
pub fn percent(p: f64) -> i64 {
    js_round(p * 100.0) as i64
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "checked non-negative integer"
)]
fn level_at(levels: &[String], i: f64) -> Option<&String> {
    (i.is_finite() && i >= 0.0 && i.fract() == 0.0)
        .then(|| levels.get(i as usize))
        .flatten()
}

/// Headline + bars for one answer.
#[must_use]
pub fn answer_summary(q: &TraceQuestion, a: Option<&TraceAnswer>) -> AnswerSummary {
    let Some(a) = a else {
        return AnswerSummary {
            headline: "no answer".into(),
            bars: Vec::new(),
            confidence: None,
        };
    };
    match a {
        TraceAnswer::Choice {
            choice,
            probabilities,
            confidence,
        } => {
            let p_of = |l: &str| {
                probabilities
                    .iter()
                    .find(|(k, _)| k == l)
                    .map_or(0.0, |(_, p)| *p)
            };
            let bars = match q {
                TraceQuestion::Choice { criteria, .. } => criteria
                    .iter()
                    .map(|(l, _)| Bar {
                        label: l.clone(),
                        p: p_of(l),
                    })
                    .collect(),
                _ => probabilities
                    .iter()
                    .map(|(l, p)| Bar {
                        label: l.clone(),
                        p: *p,
                    })
                    .collect(),
            };
            AnswerSummary {
                headline: choice.clone(),
                bars,
                confidence: Some(*confidence),
            }
        }
        TraceAnswer::Noul { noul } => AnswerSummary {
            headline: format!("{}% yes", percent(*noul)),
            bars: Vec::new(),
            confidence: None,
        },
        TraceAnswer::Score {
            score,
            probabilities,
            confidence,
        } => {
            let levels: &[String] = match q {
                TraceQuestion::Score { criteria, .. } => criteria,
                _ => &[],
            };
            let fixed = to_fixed(*score, 2);
            let headline = match level_at(levels, js_round(*score)) {
                Some(n) => format!("{fixed} \u{00b7} {n}"),
                None => fixed,
            };
            let bars = probabilities
                .iter()
                .map(|(k, p)| {
                    // Quirk kept: `Number(k)` maps "" and blanks to 0.
                    let i = if k.trim().is_empty() {
                        0.0
                    } else {
                        k.trim().parse::<f64>().unwrap_or(f64::NAN)
                    };
                    Bar {
                        label: level_at(levels, i).unwrap_or(k).clone(),
                        p: *p,
                    }
                })
                .collect();
            AnswerSummary {
                headline,
                bars,
                confidence: Some(*confidence),
            }
        }
    }
}

/// `/abort|timed? ?out/i`
#[must_use]
pub fn is_timeout(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("abort")
        || ["timeout", "timedout", "time out", "timed out"]
            .iter()
            .any(|w| e.contains(w))
}

/// What a failed judgment means (P-JEV.5); timeout decided by [`is_timeout`].
#[must_use]
pub fn failure_note(error: &str) -> String {
    if is_timeout(error) {
        format!(
            "Timed out: {error}. A timeout ends this judgment (omp keeps the previous thinking level). A local model that times out more than once is not asked again."
        )
    } else {
        format!(
            "Failed: {error}. omp tries the next judge in the chain; the next row is that attempt."
        )
    }
}

/// The Judgment backend setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the closed set of the TS union")]
pub enum JudgeSetting {
    /// A judge backend is configured.
    Configured,
    /// The backend is None: effort picks are labeled as the chat model's own (P-JEV.7).
    Off,
}

/// Live header line after `report` arrives.
#[must_use]
pub fn live_head(report: &JudgmentReport, judge: JudgeSetting) -> String {
    let who = backend_label(report);
    if let Some(err) = &report.error {
        return if is_timeout(err) {
            format!("{who} timed out")
        } else {
            format!("{who} failed, trying the next judge\u{2026}")
        };
    }
    match effort_pick(report).filter(|_| judge == JudgeSetting::Off) {
        Some(level) => format!("Thinking effort: {level} \u{00b7} chosen by {who}"),
        None => format!("{} \u{00b7} {who}", judgment_purpose(&report.questions)),
    }
}

/// One report's block head: purpose, who, latency, optional usage.
#[must_use]
pub fn report_head(r: &JudgmentReport) -> (&'static str, String, String, Option<String>) {
    (
        judgment_purpose(&r.questions),
        backend_label(r),
        format!("{} ms", fmt_num(r.ms)),
        r.usage
            .map(|u| format!("{} in \u{00b7} {} out", fmt_num(u.input), fmt_num(u.output))),
    )
}

/// The judged-state summary line.
#[must_use]
pub fn state_note(r: &JudgmentReport) -> String {
    format!(
        "Judged state \u{00b7} {} chars{}",
        fmt_num(r.state_chars),
        if r.state_truncated {
            " (preview truncated)"
        } else {
            ""
        }
    )
}

/// Settled window header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FinishView {
    /// One-line summary.
    pub text: String,
    /// Jev answered at least once (accent).
    pub jev: bool,
}

/// The collapsed one-line summary once the turn ends.
#[must_use]
pub fn finish_summary(reports: &[JudgmentReport], judge: JudgeSetting) -> FinishView {
    let n = reports.len();
    if judge == JudgeSetting::Off && n > 0 {
        let levels: Vec<Option<&str>> = reports.iter().map(effort_pick).collect();
        if let (true, Some(Some(last)), Some(r)) = (
            levels.iter().all(Option::is_some),
            levels.last(),
            reports.last(),
        ) {
            return FinishView {
                text: format!(
                    "No judge model \u{00b7} thinking effort {last}, chosen by {}",
                    backend_label(r)
                ),
                jev: false,
            };
        }
    }
    let ts = |err: bool| {
        reports
            .iter()
            .filter(|r| r.backend == JudgmentBackend::Typesafe && r.error.is_some() == err)
            .count()
    };
    let (jev, failed) = (ts(false), ts(true));
    let fallback: Vec<&JudgmentReport> = reports
        .iter()
        .filter(|r| r.backend == JudgmentBackend::Text)
        .collect();
    let other = fallback
        .last()
        .map(|r| backend_label(r))
        .unwrap_or_default();
    let text = if jev > 0 {
        let mut t = format!(
            "Jev consulted \u{00b7} {jev} judgment{}",
            if jev == 1 { "" } else { "s" }
        );
        if failed > 0 {
            let _ = write!(t, " \u{00b7} {failed} failed");
        }
        if !fallback.is_empty() {
            let _ = write!(t, " \u{00b7} {} by {other}", fallback.len());
        }
        t
    } else {
        let who = if other.is_empty() {
            "the chat model"
        } else {
            &other
        };
        let mut t = format!("{n} judgment{} by {who}", if n == 1 { "" } else { "s" });
        if failed > 0 {
            let _ = write!(t, " \u{00b7} Jev failed {failed}\u{00d7}");
        }
        t
    };
    FinishView { text, jev: jev > 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> String {
        x.to_owned()
    }
    fn q_level() -> TraceQuestion {
        TraceQuestion::Choice {
            instructions: s("How hard is this request?"),
            criteria: vec![
                (s("low"), None),
                (s("high"), Some(s("needs planning"))),
                (s("xhigh"), None),
            ],
        }
    }
    fn q_stopped() -> TraceQuestion {
        TraceQuestion::Noul {
            instructions: s("Did the turn promise to act and then stop?"),
        }
    }
    fn q_quality() -> TraceQuestion {
        TraceQuestion::Score {
            instructions: s("Rate it"),
            criteria: vec![s("poor"), s("fair"), s("good")],
        }
    }
    fn a_level(choice: &str) -> TraceAnswer {
        TraceAnswer::Choice {
            choice: s(choice),
            probabilities: vec![(s("low"), 0.1), (s("high"), 0.7), (s("xhigh"), 0.2)],
            confidence: 0.62,
        }
    }
    fn qs(ids: &[(&str, TraceQuestion)]) -> Vec<(String, TraceQuestion)> {
        ids.iter().map(|(k, q)| (s(k), q.clone())).collect()
    }
    fn report(backend: JudgmentBackend, questions: Vec<(String, TraceQuestion)>) -> JudgmentReport {
        JudgmentReport {
            backend,
            label: s("typesafe/jev-latest"),
            provider: None,
            model: None,
            ms: 1.0,
            state: s(""),
            state_chars: 0.0,
            state_truncated: false,
            questions,
            answers: None,
            error: None,
            usage: None,
        }
    }

    #[test]
    fn purpose_from_ids() {
        assert_eq!(
            judgment_purpose(&qs(&[("level", q_level())])),
            "Auto-thinking effort"
        );
        assert_eq!(
            judgment_purpose(&qs(&[("bucket", q_level())])),
            "Auto-thinking effort"
        );
        assert_eq!(
            judgment_purpose(&qs(&[("stopped", q_stopped())])),
            "Unexpected-stop check"
        );
        assert_eq!(
            judgment_purpose(&qs(&[("file0", q_stopped()), ("file1", q_stopped())])),
            "Git AI staging"
        );
        assert_eq!(
            judgment_purpose(&qs(&[
                ("level", q_level()),
                ("stopped", q_stopped()),
                ("quality", q_quality())
            ])),
            "Agent judge() call"
        );
        assert_eq!(judgment_purpose(&[]), "Agent judge() call");
    }

    #[test]
    fn jev_consulted_only_when_answered() {
        let failed = JudgmentReport {
            error: Some(s("503")),
            ..report(JudgmentBackend::Typesafe, vec![])
        };
        let text = report(JudgmentBackend::Text, vec![]);
        assert!(!jev_consulted(&[failed.clone(), text.clone()]));
        assert!(!jev_consulted(&[text]));
        assert!(jev_consulted(&[
            failed,
            report(JudgmentBackend::Typesafe, vec![])
        ]));
    }

    #[test]
    fn answer_summaries() {
        let quality = TraceAnswer::Score {
            score: 1.6,
            probabilities: vec![(s("0"), 0.1), (s("1"), 0.2), (s("2"), 0.7)],
            confidence: 0.55,
        };
        let sc = answer_summary(&q_quality(), Some(&quality));
        assert_eq!(sc.headline, "1.60 \u{00b7} good");
        assert_eq!(
            sc.bars.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
            ["poor", "fair", "good"]
        );
        let ch = answer_summary(&q_level(), Some(&a_level("high")));
        assert_eq!(ch.headline, "high");
        assert_eq!(
            ch.bars.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(),
            ["low", "high", "xhigh"]
        );
        assert_eq!(
            answer_summary(&q_stopped(), Some(&TraceAnswer::Noul { noul: 0.08 })).headline,
            "8% yes"
        );
        assert_eq!(answer_summary(&q_stopped(), None).headline, "no answer");
    }

    #[test]
    fn backend_labels() {
        let mut r = report(JudgmentBackend::Typesafe, vec![]);
        r.model = Some(s("jev-1.13.0"));
        assert_eq!(backend_label(&r), "Jev (jev-1.13.0)");
        r.model = None;
        assert_eq!(backend_label(&r), "Jev (typesafe/jev-latest)");
        let mut t = report(JudgmentBackend::Text, vec![]);
        t.provider = Some(s("anthropic"));
        t.model = Some(s("claude-fable-5-1"));
        t.label = s("x");
        assert_eq!(backend_label(&t), "anthropic/claude-fable-5-1");
        t.provider = None;
        t.label = s("local/tiny");
        assert_eq!(backend_label(&t), "local/tiny");
    }

    #[test]
    fn effort_pick_cases() {
        let mut r = report(JudgmentBackend::Text, qs(&[("level", q_level())]));
        r.answers = Some(vec![(s("level"), a_level("high"))]);
        assert_eq!(effort_pick(&r), Some("high"));
        let errd = JudgmentReport {
            error: Some(s("aborted")),
            ..r.clone()
        };
        assert_eq!(effort_pick(&errd), None);
        assert_eq!(effort_pick(&JudgmentReport { answers: None, ..r }), None);
        let mut st = report(JudgmentBackend::Text, qs(&[("stopped", q_stopped())]));
        st.answers = Some(vec![(s("stopped"), TraceAnswer::Noul { noul: 0.9 })]);
        assert_eq!(effort_pick(&st), None);
    }

    #[test]
    fn view_texts() {
        assert!(
            is_timeout("Request timed out") && is_timeout("AbortError") && !is_timeout("503 busy")
        );
        assert_eq!(
            failure_note("x"),
            "Failed: x. omp tries the next judge in the chain; the next row is that attempt."
        );
        let mut r = report(JudgmentBackend::Text, qs(&[("level", q_level())]));
        r.label = s("anthropic/c");
        r.answers = Some(vec![(s("level"), a_level("high"))]);
        assert_eq!(
            live_head(&r, JudgeSetting::Off),
            "Thinking effort: high \u{00b7} chosen by anthropic/c"
        );
        assert_eq!(
            live_head(&r, JudgeSetting::Configured),
            "Auto-thinking effort \u{00b7} anthropic/c"
        );
        assert_eq!(
            finish_summary(&[r.clone()], JudgeSetting::Off).text,
            "No judge model \u{00b7} thinking effort high, chosen by anthropic/c"
        );
        assert_eq!(
            finish_summary(&[r.clone()], JudgeSetting::Configured).text,
            "1 judgment by anthropic/c"
        );
        let failed = JudgmentReport {
            error: Some(s("503")),
            ..report(JudgmentBackend::Typesafe, vec![])
        };
        assert_eq!(
            finish_summary(&[failed.clone(), r.clone()], JudgeSetting::Configured).text,
            "2 judgments by anthropic/c \u{00b7} Jev failed 1\u{00d7}"
        );
        let ok = report(JudgmentBackend::Typesafe, vec![]);
        let v = finish_summary(&[ok, failed, r], JudgeSetting::Configured);
        assert_eq!(
            v.text,
            "Jev consulted \u{00b7} 1 judgment \u{00b7} 1 failed \u{00b7} 1 by anthropic/c"
        );
        assert!(v.jev);
    }

    use serde_json::Value as Json;

    fn arr(j: &Json, k: &str) -> Vec<Json> {
        j.get(k).and_then(Json::as_array).expect(k).clone()
    }
    fn st(j: &Json, k: &str) -> Option<String> {
        j.get(k).and_then(Json::as_str).map(str::to_owned)
    }
    fn num(j: &Json, k: &str) -> Option<f64> {
        j.get(k).and_then(Json::as_f64)
    }
    /// A record sent as `Object.entries` (JS key order kept).
    fn entries(j: &Json, k: &str) -> Vec<(String, Json)> {
        arr(j, k)
            .iter()
            .map(|e| (e[0].as_str().expect("key").to_owned(), e[1].clone()))
            .collect()
    }
    fn probs(j: &Json) -> Vec<(String, f64)> {
        entries(j, "probabilities")
            .into_iter()
            .map(|(k, v)| (k, v.as_f64().expect("p")))
            .collect()
    }
    fn golden_question(q: &Json) -> TraceQuestion {
        let instructions = st(q, "instructions").expect("instructions");
        match st(q, "type").as_deref() {
            Some("choice") => TraceQuestion::Choice {
                instructions,
                criteria: entries(q, "criteria")
                    .into_iter()
                    .map(|(k, v)| (k, v.as_str().map(str::to_owned)))
                    .collect(),
            },
            Some("score") => TraceQuestion::Score {
                instructions,
                criteria: arr(q, "criteria")
                    .iter()
                    .map(|c| c.as_str().expect("level").to_owned())
                    .collect(),
            },
            _ => TraceQuestion::Noul { instructions },
        }
    }
    fn golden_answer(a: &Json) -> TraceAnswer {
        match st(a, "type").as_deref() {
            Some("choice") => TraceAnswer::Choice {
                choice: st(a, "choice").expect("choice"),
                probabilities: probs(a),
                confidence: num(a, "confidence").expect("confidence"),
            },
            Some("score") => TraceAnswer::Score {
                score: num(a, "score").expect("score"),
                probabilities: probs(a),
                confidence: num(a, "confidence").expect("confidence"),
            },
            _ => TraceAnswer::Noul {
                noul: num(a, "noul").expect("noul"),
            },
        }
    }

    #[test]
    fn golden_matches_ts() {
        let g: Json = serde_json::from_str(include_str!(
            "../../../../../fixtures/lucid-ui/chat/judgment.json"
        ))
        .expect("golden parses");
        for c in arr(&g, "summaries") {
            let q = golden_question(c.get("q").expect("q"));
            let a = c.get("a").filter(|a| !a.is_null()).map(golden_answer);
            let o = c.get("out").expect("out");
            let want = AnswerSummary {
                headline: st(o, "headline").expect("headline"),
                bars: arr(o, "bars")
                    .iter()
                    .map(|b| Bar {
                        label: st(b, "label").expect("label"),
                        p: num(b, "p").expect("p"),
                    })
                    .collect(),
                confidence: num(o, "confidence"),
            };
            assert_eq!(answer_summary(&q, a.as_ref()), want, "{c}");
        }
        for c in arr(&g, "labels") {
            let r = c.get("r").expect("r");
            let mut rep = report(JudgmentBackend::Text, Vec::new());
            rep.backend = if st(r, "backend").as_deref() == Some("typesafe") {
                JudgmentBackend::Typesafe
            } else {
                JudgmentBackend::Text
            };
            rep.label = st(r, "label").expect("label");
            rep.provider = st(r, "provider");
            rep.model = st(r, "model");
            assert_eq!(Some(backend_label(&rep)), st(&c, "out"), "{c}");
        }
        for c in arr(&g, "purposes") {
            let qs: Vec<(String, TraceQuestion)> = arr(&c, "ids")
                .iter()
                .map(|i| {
                    let instructions = String::new();
                    (
                        i.as_str().expect("id").to_owned(),
                        TraceQuestion::Noul { instructions },
                    )
                })
                .collect();
            assert_eq!(Some(judgment_purpose(&qs).to_owned()), st(&c, "out"), "{c}");
        }
        for c in arr(&g, "failures") {
            let e = st(&c, "error").expect("error");
            assert_eq!(Some(failure_note(&e)), st(&c, "out"), "{c}");
        }
    }

    #[test]
    fn score_headline_rounds_like_to_fixed() {
        let q = TraceQuestion::Noul {
            instructions: String::new(),
        };
        let a = TraceAnswer::Score {
            score: 1.125,
            probabilities: Vec::new(),
            confidence: 1.0,
        };
        assert_eq!(answer_summary(&q, Some(&a)).headline, "1.13");
    }
}
