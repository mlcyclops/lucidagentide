// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `inspect_text` of scanner.py: text in, findings out. A change there is made here too.

use crate::tables;

/// A finding type of harness/contracts.ts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    UnicodeTagBlock,
    ZeroWidth,
    BidiControl,
    PrivateUseArea,
    Format,
    Homoglyph,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::UnicodeTagBlock => "unicode-tag-block",
            Self::ZeroWidth => "zero-width",
            Self::BidiControl => "bidi-control",
            Self::PrivateUseArea => "private-use-area",
            Self::Format => "unicode-category-cf",
            Self::Homoglyph => "mixed-script-homoglyph",
        }
    }

    pub(crate) fn severity(self) -> &'static str {
        match self {
            Self::UnicodeTagBlock => "critical",
            Self::ZeroWidth | Self::BidiControl | Self::Homoglyph => "high",
            Self::PrivateUseArea | Self::Format => "medium",
        }
    }
}

/// One finding. `index` counts code points from the start of the text.
#[derive(Debug, PartialEq)]
pub(crate) struct Finding {
    pub(crate) kind: Kind,
    pub(crate) code: u32,
    pub(crate) index: usize,
}

/// The Unicode name of a character a finding carries.
pub(crate) fn char_name(code: u32) -> &'static str {
    match tables::NAMES.binary_search_by_key(&code, |&(c, _)| c) {
        Ok(i) => tables::NAMES[i].1,
        Err(_) => "<unnamed>",
    }
}

fn within(ranges: &[(u32, u32)], code: u32) -> bool {
    let after = ranges.partition_point(|&(first, _)| first <= code);
    after > 0 && code <= ranges[after - 1].1
}

fn classify(code: u32) -> Option<Kind> {
    // ASCII holds none of these, and is most of what is scanned.
    if code < 0x80 {
        return None;
    }
    if (0xE0000..=0xE007F).contains(&code) {
        Some(Kind::UnicodeTagBlock)
    } else if tables::ZERO_WIDTH.contains(&code) {
        Some(Kind::ZeroWidth)
    } else if tables::BIDI.contains(&code) {
        Some(Kind::BidiControl)
    } else if matches!(code, 0xE000..=0xF8FF | 0xF_0000..=0xF_FFFD | 0x10_0000..=0x10_FFFD) {
        Some(Kind::PrivateUseArea)
    } else if within(tables::FORMAT, code) {
        Some(Kind::Format)
    } else {
        None
    }
}

/// Every finding in `text`, a list of code points, sorted by index.
pub(crate) fn inspect(text: &[u32]) -> Vec<Finding> {
    let mut findings: Vec<Finding> = text
        .iter()
        .enumerate()
        .filter_map(|(index, &code)| classify(code).map(|kind| Finding { kind, code, index }))
        .collect();

    // A token is a run of letters and marks. One that holds a Latin letter flags its Latin look-alikes.
    let mut start = 0;
    let mut latin = false;
    for index in 0..=text.len() {
        let code = text.get(index).copied();
        if let Some(code) = code.filter(|&c| within(tables::WORD, c)) {
            latin |= within(tables::LATIN, code);
            continue;
        }
        if latin {
            for (index, &code) in text.iter().enumerate().take(index).skip(start) {
                if tables::CONFUSABLE.contains(&code) {
                    findings.push(Finding {
                        kind: Kind::Homoglyph,
                        code,
                        index,
                    });
                }
            }
        }
        latin = false;
        start = index + 1;
    }
    findings.sort_by_key(|f| f.index);
    findings
}
