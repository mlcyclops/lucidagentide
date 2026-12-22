// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Port of `desktop/viz_artifact_gate.test.ts` (P-WORLDS.BUILD1, ADR-0653).
//! The three host sample games come from `tests/fixtures/viz_samples.json` (generated from the renderer
//! constants by diff/gen.ts). The TS regexes are hand-matched below on ASCII word boundaries.

use lucid_attach::viz_artifact_gate::{
    ARTIFACT_GONE_DOC, ArtifactScanVerdict, VIZ_ARTIFACT_CSP, VIZ_ARTIFACT_KEEP,
    VIZ_ARTIFACT_MAX_CHARS, VIZ_ARTIFACT_SANDBOX, VIZ_ARTIFACT_TTL_MS, VizArtifactGate,
    VizArtifactStore, artifact_frame_doc, artifact_frame_headers, artifact_shape_problem,
    gate_viz_artifact,
};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;

const SAMPLES: &str = include_str!("fixtures/viz_samples.json");

fn samples() -> (usize, Vec<String>) {
    let v: Value = serde_json::from_str(SAMPLES).expect("samples json");
    let max =
        usize::try_from(v["max_bytes"].as_u64().expect("max_bytes")).expect("max_bytes fits usize");
    let list = v["samples"]
        .as_array()
        .expect("samples")
        .iter()
        .map(|s| s.as_str().expect("sample string").to_string())
        .collect();
    (max, list)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "signature fixed by the scan callback type"
)]
fn pass(_: &str) -> Result<Option<ArtifactScanVerdict>, ()> {
    Ok(Some(ArtifactScanVerdict {
        block: false,
        reason: String::new(),
    }))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Every index where the ASCII-lowercase `needle` occurs in the lowercased haystack.
fn finds(hay: &str, needle: &str) -> Vec<usize> {
    let h = hay.to_ascii_lowercase();
    h.match_indices(needle).map(|(i, _)| i).collect()
}

/// `\bword\b` (ASCII boundaries), case-insensitive.
fn has_word(hay: &str, word: &str) -> bool {
    let b = hay.as_bytes();
    finds(hay, word).into_iter().any(|i| {
        let before = i == 0 || !is_word(b[i - 1]);
        let end = i + word.len();
        before && (end >= b.len() || !is_word(b[end]))
    })
}

/// `word\s*<next>` with no boundary before `word`.
fn has_then(hay: &str, word: &str, next: u8) -> bool {
    let b = hay.as_bytes();
    finds(hay, word).into_iter().any(|i| {
        let rest = &b[i + word.len()..];
        let skip = rest.iter().take_while(|c| c.is_ascii_whitespace()).count();
        rest.get(skip) == Some(&next)
    })
}

/// `\bword\s*<next>` where `word` is preceded by a boundary.
fn has_word_then(hay: &str, word: &str, next: u8) -> bool {
    let b = hay.as_bytes();
    finds(hay, word).into_iter().any(|i| {
        let before = i == 0 || !is_word(b[i - 1]);
        let rest = &b[i + word.len()..];
        let skip = rest.iter().take_while(|c| c.is_ascii_whitespace()).count();
        before && rest.get(skip) == Some(&next)
    })
}

/// `\b(src|href|action|srcset)\s*=`
fn has_attr_assignment(hay: &str) -> bool {
    ["src", "href", "action", "srcset"].iter().any(|w| {
        let b = hay.as_bytes();
        finds(hay, w).into_iter().any(|i| {
            let before = i == 0 || !is_word(b[i - 1]);
            let mut j = i + w.len();
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            before && b.get(j) == Some(&b'=')
        })
    })
}

/// `//[a-z0-9.-]+\.[a-z]{2,}` (case-insensitive)
fn has_slashes_domain(hay: &str) -> bool {
    let b = hay.to_ascii_lowercase().into_bytes();
    let n = b.len();
    (0..n.saturating_sub(1))
        .filter(|&i| b[i] == b'/' && b[i + 1] == b'/')
        .any(|i| {
            let run: Vec<u8> = b[i + 2..]
                .iter()
                .copied()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == b'.' || *c == b'-')
                .collect();
            (1..run.len()).any(|d| {
                run[d] == b'.'
                    && run.len() > d + 2
                    && run[d + 1].is_ascii_lowercase()
                    && run[d + 2].is_ascii_lowercase()
            })
        })
}

#[test]
fn ts_viz_artifact_gate_a_clean_html_game_passes_every_host_sample() {
    let (_, list) = samples();
    assert_eq!(list.len(), 3);
    assert_eq!(
        gate_viz_artifact(Some("<div>demo</div>"), pass),
        VizArtifactGate::Ok
    );
    for g in &list {
        assert_eq!(gate_viz_artifact(Some(g), pass), VizArtifactGate::Ok);
    }
}

#[test]
fn ts_viz_artifact_gate_p_worlds_games3_every_host_sample_is_a_whole_document_under_the_cap_with_no_network_storage_eval_frame_or_external_url()
 {
    let (max_bytes, list) = samples();
    for html in &list {
        assert!(html.len() <= max_bytes, "SAMPLE_MAX_BYTES");
        assert!(utf16_len(html) <= VIZ_ARTIFACT_MAX_CHARS);
        assert!(!has_word(html, "fetch"), "fetch");
        for w in [
            "xmlhttprequest",
            "websocket",
            "eventsource",
            "sendbeacon",
            "localstorage",
            "sessionstorage",
            "indexeddb",
            "document.cookie",
            "<iframe",
            "new function",
        ] {
            assert!(finds(html, w).is_empty(), "{w}");
        }
        assert!(!has_word_then(html, "eval", b'('), "eval(");
        assert!(!has_then(html, "import", b'('), "import(");
        assert!(!has_attr_assignment(html), "src/href/action/srcset =");
        assert!(finds(html, "http:").is_empty() && finds(html, "https:").is_empty());
        assert!(!has_slashes_domain(html), "//domain.tld");
        assert!(!has_then(html, "url", b'('), "url(");
    }
}

#[test]
fn ts_viz_artifact_gate_a_scanner_block_blocks_with_its_reason() {
    let v = gate_viz_artifact(Some("<div>demo</div>"), |_| {
        Ok(Some(ArtifactScanVerdict {
            block: true,
            reason: "bidi-control at 120".into(),
        }))
    });
    assert_eq!(
        v,
        VizArtifactGate::Blocked {
            reason: "the security scan blocked it: bidi-control at 120".into()
        }
    );
}

#[test]
fn ts_viz_artifact_gate_a_scan_that_throws_or_answers_nothing_or_malformed_blocks() {
    let throws = gate_viz_artifact(Some("<div>demo</div>"), |_| Err(()));
    match throws {
        VizArtifactGate::Blocked { reason } => assert!(reason.contains("fail-closed"), "{reason}"),
        VizArtifactGate::Ok => panic!("a throwing scan must block"),
    }
    // Malformed verdicts (missing or non-boolean `block`) are unrepresentable; "no verdict" is the Rust form.
    let none = gate_viz_artifact(Some("<div>demo</div>"), |_| Ok(None));
    assert_eq!(
        none,
        VizArtifactGate::Blocked {
            reason: "fail-closed: the security scan gave no valid verdict".into()
        }
    );
}

#[test]
fn ts_viz_artifact_gate_shape_problems_block_before_any_scan() {
    let scanned = Cell::new(0);
    let long = format!("<div>{}</div>", "x".repeat(VIZ_ARTIFACT_MAX_CHARS));
    let bad: [Option<&str>; 6] = [
        None,
        None,
        Some(""),
        Some("   "),
        Some("just some words"),
        Some(&long),
    ];
    for b in bad {
        let v = gate_viz_artifact(b, |_| {
            scanned.set(scanned.get() + 1);
            pass("")
        });
        assert!(matches!(v, VizArtifactGate::Blocked { .. }), "{b:?}");
        assert!(artifact_shape_problem(b).is_some());
    }
    assert_eq!(scanned.get(), 0);
}

fn store() -> (VizArtifactStore, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(0u64));
    let n = Rc::new(Cell::new(0u32));
    let (now2, n2) = (Rc::clone(&now), Rc::clone(&n));
    let s = VizArtifactStore::new(
        Box::new(move || now2.get()),
        Box::new(move || {
            n2.set(n2.get() + 1);
            format!("id-{}", n2.get())
        }),
    );
    (s, now)
}

#[test]
fn ts_viz_artifact_gate_ids_are_minted_expire_after_the_ttl_and_can_be_dropped() {
    let (mut s, now) = store();
    let a = s.put("<div>a</div>");
    assert_eq!(s.get(&a).as_deref(), Some("<div>a</div>"));
    assert_eq!(s.get("nope"), None);
    now.set(VIZ_ARTIFACT_TTL_MS + 1);
    assert_eq!(s.get(&a), None);
    let b = s.put("<div>b</div>");
    assert!(s.drop_id(&b));
    assert_eq!(s.get(&b), None);
}

#[test]
fn ts_viz_artifact_gate_the_oldest_goes_past_the_cap() {
    let (mut s, _) = store();
    let first = s.put("<div>0</div>");
    for i in 1..=VIZ_ARTIFACT_KEEP {
        s.put(&format!("<div>{i}</div>"));
    }
    assert_eq!(s.get(&first), None);
    assert_eq!(
        s.get(&format!("id-{}", VIZ_ARTIFACT_KEEP + 1)),
        Some(format!("<div>{VIZ_ARTIFACT_KEEP}</div>"))
    );
}

#[test]
fn ts_viz_artifact_gate_the_default_ids_are_unguessable_uuids() {
    let mut s = VizArtifactStore::with_system_clock();
    let id = s.put("<div>x</div>");
    assert_eq!(id.len(), 36, "{id}");
    assert!(
        id.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c) || c == b'-'),
        "{id}"
    );
    assert_ne!(id, s.put("<div>y</div>"));
}

#[test]
fn ts_viz_artifact_gate_the_adrs_csp_nothing_but_inline_script_and_style_no_network() {
    assert!(VIZ_ARTIFACT_CSP.contains("default-src 'none'"));
    assert!(VIZ_ARTIFACT_CSP.contains("script-src 'unsafe-inline'"));
    assert!(VIZ_ARTIFACT_CSP.contains("style-src 'unsafe-inline'"));
    for bad in [
        "connect-src",
        "img-src",
        "http",
        "*",
        "'self'",
        "unsafe-eval",
    ] {
        assert!(!VIZ_ARTIFACT_CSP.contains(bad), "{bad}");
    }
    let h = artifact_frame_headers();
    let get = |k: &str| h.iter().find(|(n, _)| *n == k).map(|(_, v)| *v);
    assert_eq!(get("content-security-policy"), Some(VIZ_ARTIFACT_CSP));
    assert_eq!(get("cache-control"), Some("no-store"));
    assert_eq!(get("x-content-type-options"), Some("nosniff"));
}

#[test]
fn ts_viz_artifact_gate_the_artifact_sits_in_a_srcdoc_child_sandboxed_to_scripts_only_attribute_escaped()
 {
    assert_eq!(VIZ_ARTIFACT_SANDBOX, "allow-scripts");
    let evil = "<div>\"></iframe><script>parent.x=1</script>&amp;</div>";
    let doc = artifact_frame_doc(evil);
    assert!(doc.contains("sandbox=\"allow-scripts\""));
    assert!(!doc.contains("allow-same-origin"));
    assert!(doc.contains("srcdoc=\"&lt;div&gt;&quot;&gt;&lt;/iframe&gt;&lt;script&gt;parent.x=1&lt;/script&gt;&amp;amp;&lt;/div&gt;\""));
    assert_eq!(doc.matches("<iframe").count(), 1);
    assert_eq!(doc.matches("<script").count(), 0);
    assert!(!ARTIFACT_GONE_DOC.contains("<script"));
}
