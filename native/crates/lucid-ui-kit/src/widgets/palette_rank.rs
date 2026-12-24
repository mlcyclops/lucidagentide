// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The fuzzy ranking behind the command palette (`desktop/renderer/palette_rank.ts`, P-SEARCH.1,
//! ADR-0746), with the `scoreNode` it builds on (`desktop/renderer/kg_search.ts`).
//!
//! Exact title (1000), prefix (800), word start (600), substring (400), hint or keyword segment
//! start (300), hint or keyword substring (200), then an in-order title subsequence (100..=150,
//! tightness ordered). A multi-word query also matches when every word matches somewhere; the
//! weakest word sets the score. Equal scores go to the shorter title, then caller order.

/// Something the palette can rank.
pub trait Rankable {
    /// The title.
    fn title(&self) -> &str;
    /// A hint shown beside the title, searched as a path segment.
    fn hint(&self) -> Option<&str> {
        None
    }
    /// Extra search words, `/`-separated.
    fn keywords(&self) -> Option<&str> {
        None
    }
    /// The `icons.ts` glyph the palette draws before the title.
    fn icon(&self) -> &'static str {
        "command"
    }
}

/// First occurrence of `q` in `s` at or after `from` (char positions, like JS `indexOf`).
fn index_of(s: &[char], q: &[char], from: usize) -> Option<usize> {
    if q.len() > s.len() {
        return None;
    }
    (from..=s.len() - q.len()).find(|&i| s[i..].starts_with(q))
}

/// `kg_search.ts` `wordStart`: position `i` of `s` starts a word (the first char, after a
/// non-ASCII-alphanumeric, or a lower-to-Upper camelCase hump in the ORIGINAL casing).
fn word_start(s: &[char], i: usize) -> bool {
    let (Some(&prev), Some(&cur)) = (i.checked_sub(1).and_then(|p| s.get(p)), s.get(i)) else {
        return i == 0;
    };
    !prev.is_ascii_alphanumeric() || (prev.is_ascii_lowercase() && cur.is_uppercase())
}

/// `kg_search.ts` `scoreNode` with no id (the palette passes `""`): exact, prefix, word start and
/// substring (each less its position, capped at 99), then the title subsequence.
fn score_title(name: &str, q: &[char]) -> Option<i32> {
    let orig: Vec<char> = name.chars().collect();
    let ln: Vec<char> = name.to_lowercase().chars().collect();
    if ln == q {
        return Some(1000);
    }
    if ln.starts_with(q) {
        return Some(800);
    }
    let penalty = |at: usize| i32::try_from(at.min(99)).unwrap_or(99);
    let mut first = None;
    let mut at = index_of(&ln, q, 0);
    while let Some(i) = at {
        first.get_or_insert(i);
        if word_start(&orig, i) {
            return Some(600 - penalty(i));
        }
        at = index_of(&ln, q, i + 1);
    }
    if let Some(f) = first {
        return Some(400 - penalty(f));
    }
    let (mut qi, mut start, mut end) = (0, None, 0);
    for (i, &c) in ln.iter().enumerate() {
        if qi == q.len() {
            break;
        }
        if c == q[qi] {
            start.get_or_insert(i);
            end = i;
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    let span = end + 1 - start.unwrap_or(0);
    let slack = i32::try_from(span - q.len()).unwrap_or(i32::MAX);
    Some(100 + (50 - slack).max(0))
}

/// `palette_rank.ts` `scoreItem`: the title's kind (position folded away), else the hint and
/// keywords, else the title subsequence.
fn score_item(title: &str, alt: &[char], q: &[char]) -> Option<i32> {
    let t = score_title(title, q);
    if let Some(t) = t.filter(|&t| t > 150) {
        return Some(if t >= 800 {
            t
        } else if t > 500 {
            600
        } else {
            400
        });
    }
    let mut at = index_of(alt, q, 0);
    if at.is_some() {
        while let Some(i) = at {
            if i == 0 || "/#.\\_- ".contains(alt[i - 1]) {
                return Some(300);
            }
            at = index_of(alt, q, i + 1);
        }
        return Some(200);
    }
    t
}

/// Best match first. An empty (or blank) query keeps every item in the given order.
pub fn rank_palette<'a, T: Rankable>(items: &'a [T], query: &str) -> Vec<&'a T> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items.iter().collect();
    }
    let qc: Vec<char> = q.chars().collect();
    let words: Vec<Vec<char>> = q.split_whitespace().map(|w| w.chars().collect()).collect();
    let mut hits: Vec<(&T, i32)> = Vec::new();
    for item in items {
        let alt: Vec<char> = [item.hint(), item.keywords()]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("/")
            .to_lowercase()
            .chars()
            .collect();
        let mut score = score_item(item.title(), &alt, &qc);
        if words.len() > 1 {
            let weakest = words
                .iter()
                .map(|w| score_item(item.title(), &alt, w))
                .collect::<Option<Vec<_>>>();
            if let Some(w) = weakest.and_then(|s| s.into_iter().min())
                && w > score.unwrap_or(-1)
            {
                score = Some(w);
            }
        }
        if let Some(s) = score {
            hits.push((item, s));
        }
    }
    // The tie-break counts UTF-16 units, as JS `length` does.
    hits.sort_by_key(|&(item, s)| (std::cmp::Reverse(s), item.title().encode_utf16().count()));
    hits.into_iter().map(|(item, _)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Row(&'static str, Option<&'static str>, Option<&'static str>);

    impl Rankable for Row {
        fn title(&self) -> &str {
            self.0
        }
        fn hint(&self) -> Option<&str> {
            self.1
        }
        fn keywords(&self) -> Option<&str> {
            self.2
        }
    }

    fn items() -> Vec<Row> {
        vec![
            Row("Open Security panel", Some("panel"), None),
            Row(
                "Settings: Theme",
                Some("Appearance"),
                Some("light and dark/theme/dark/light/color"),
            ),
            Row(
                "Security",
                Some("view"),
                Some("Findings, quarantine & approvals"),
            ),
            Row("New session", None, None),
            Row(
                "Settings: Workspace",
                Some("Workspace & profile"),
                Some("folder/repo/git"),
            ),
        ]
    }

    fn titles(rows: &[Row], q: &str) -> Vec<&'static str> {
        rank_palette(rows, q).iter().map(|r| r.0).collect()
    }

    #[test]
    fn empty_query_keeps_every_item_in_order() {
        let rows = items();
        assert_eq!(
            titles(&rows, "  "),
            rows.iter().map(|r| r.0).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_prefix_outranks_a_later_substring() {
        assert_eq!(
            titles(&items(), "secur")[..2],
            ["Security", "Open Security panel"]
        );
    }

    #[test]
    fn an_in_order_subsequence_matches_out_of_order_does_not() {
        assert!(titles(&items(), "osp").contains(&"Open Security panel"));
        assert!(!titles(&items(), "pso").contains(&"Open Security panel"));
    }

    #[test]
    fn keywords_and_hints_are_searched() {
        assert_eq!(titles(&items(), "quarantine"), ["Security"]);
        assert_eq!(titles(&items(), "repo"), ["Settings: Workspace"]);
    }

    #[test]
    fn several_words_match_when_each_matches_somewhere() {
        assert_eq!(titles(&items(), "dark theme")[0], "Settings: Theme");
        assert_eq!(titles(&items(), "dark zebra"), Vec::<&str>::new());
    }

    #[test]
    fn per_word_prefixes_beat_a_loose_whole_query_subsequence() {
        let rows = [
            Row("Reset theater", None, None),
            Row("Settings: Theme", None, None),
        ];
        assert_eq!(titles(&rows, "set the")[0], "Settings: Theme");
    }

    #[test]
    fn equal_match_kinds_go_to_the_shorter_title() {
        let rows = [
            Row("Settings: Vault destinations (Enterprise)", None, None),
            Row("Settings: Credential vault", None, None),
        ];
        assert_eq!(titles(&rows, "vault")[0], "Settings: Credential vault");
    }

    #[test]
    fn nothing_matching_returns_nothing() {
        assert_eq!(titles(&items(), "zzzq"), Vec::<&str>::new());
    }

    #[test]
    fn a_late_keyword_substring_outranks_a_title_subsequence() {
        let rows = [
            Row("Help with local logs", Some("command"), None),
            Row(
                "Settings: Personalization",
                Some("Appearance"),
                Some(
                    "accent color/wallpaper/background image/display name/avatar/greeting/windows hello",
                ),
            ),
        ];
        assert_eq!(
            titles(&rows, "hello"),
            ["Settings: Personalization", "Help with local logs"]
        );
    }
}
