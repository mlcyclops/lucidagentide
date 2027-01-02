// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `isDangerousCodepoint` of `harness/export/safe_export.ts`: what no export and no prompt block carries as it is.

/// Whether a code point is written out as its number: a control but newline and tab, or one of the general categories
/// Cf (format), Co (private use), Zl and Zp (line and paragraph separator), and the whole Tag block.
#[must_use]
pub const fn hidden_code_point(c: u32) -> bool {
    matches!(
        c,
        0..=0x08
            | 0x0B..=0x1F
            | 0x7F..=0x9F
            | 0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xE000..=0xF8FF
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE007F
            | 0xF0000..=0xFFFFD
            | 0x0010_0000..=0x0010_FFFD
    )
}
