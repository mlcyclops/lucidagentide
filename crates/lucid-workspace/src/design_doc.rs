// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of desktop/design_doc.ts (POSIX path semantics for join).
#![allow(unused_variables)]

pub const DESIGN_DOC_NAME: &str = "DESIGN.md";
pub const MAX_DESIGN_CHARS: usize = 12_000; // UTF-16 code units, as in TS

/// node:path join(workspaceDir, "DESIGN.md") (normalizing, POSIX).
pub fn design_doc_path(workspace_dir: &str) -> String {
    unimplemented!()
}

/// /(^|[\\/])DESIGN.md$/i
pub fn is_design_doc_path(p: &str) -> bool {
    unimplemented!()
}

/// "" for None / blank (JS trim semantics); clipped at MAX_DESIGN_CHARS UTF-16 units.
pub fn design_invariants_block(design_md: Option<&str>) -> String {
    unimplemented!()
}
