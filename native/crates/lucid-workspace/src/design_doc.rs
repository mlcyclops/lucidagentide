// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Port of desktop/design_doc.ts (join follows the host, as node:path does).

use crate::git_broker::w;
use crate::js::{js_trim, posix_join};

/// File name of the design invariants document.
pub const DESIGN_DOC_NAME: &str = "DESIGN.md";
/// Clip length for the design block, in UTF-16 code units as in TS.
pub const MAX_DESIGN_CHARS: usize = 12_000;

/// The host's node:path join(workspaceDir, "DESIGN.md"): win32 on Windows (keeps UNC shares), else POSIX.
pub fn design_doc_path(workspace_dir: &str) -> String {
    let join: fn(&[&str]) -> String = if cfg!(windows) { w::join } else { posix_join };
    join(&[workspace_dir, DESIGN_DOC_NAME])
}

/// /(^|[\\/])DESIGN.md$/i with the TS quirk kept: the name is interpolated unescaped, so the "." matches any
/// code unit except a line terminator. Case folding is ASCII only (JS /i without the u flag).
pub fn is_design_doc_path(p: &str) -> bool {
    let u: Vec<u16> = p.encode_utf16().collect();
    let n = u.len();
    if n < 9 {
        return false;
    }
    let t = &u[n - 9..];
    let eq = |a: u16, b: u8| a < 128 && u8::try_from(a).is_ok_and(|x| x.eq_ignore_ascii_case(&b));
    let ok = "DESIGN".bytes().zip(&t[..6]).all(|(b, &a)| eq(a, b))
        && !matches!(t[6], 0x0A | 0x0D | 0x2028 | 0x2029)
        && eq(t[7], b'M')
        && eq(t[8], b'D');
    ok && (n == 9 || matches!(u[n - 10], 0x5C | 0x2F))
}

/// "" for None / blank (JS trim semantics); clipped at `MAX_DESIGN_CHARS` UTF-16 units.
pub fn design_invariants_block(design_md: Option<&str>) -> String {
    let body = js_trim(design_md.unwrap_or(""));
    if body.is_empty() {
        return String::new();
    }
    let u: Vec<u16> = body.encode_utf16().collect();
    let clipped = if u.len() > MAX_DESIGN_CHARS {
        format!(
            "{}\n\u{2026}(truncated \u{2014} see DESIGN.md)",
            String::from_utf16_lossy(&u[..MAX_DESIGN_CHARS])
        )
    } else {
        body.to_string()
    };
    format!(
        "<design-invariants>\nThis project has DESIGN.md invariants. Honor them in ALL UI / design / styling work \u{2014} layout, spacing, color, typography, components, copy tone, and accessibility. If a request would conflict with them, say so and propose an option that fits rather than silently violating them.\n\n{clipped}\n</design-invariants>"
    )
}

#[cfg(test)]
mod tests {
    use super::w;

    #[test]
    fn windows_join_keeps_unc_share_and_uses_backslashes() {
        assert_eq!(
            w::join(&["//server/share/ws", "DESIGN.md"]),
            r"\\server\share\ws\DESIGN.md"
        );
        assert_eq!(w::join(&[r"C:\work", "DESIGN.md"]), r"C:\work\DESIGN.md");
    }
}
