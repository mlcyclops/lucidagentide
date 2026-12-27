// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Characterization tests for `desktop/attach_kinds.ts` (it has no TS tests): the table, the limits and the
//! pure functions, with the edge cases that pin current behavior.

use lucid_attach::attach_kinds::{
    ATTACH_LIMITS, AttachExtract, AttachKind, attach_ext, attach_kind_of, attach_refusal,
    ext_table, format_bytes, refused_table,
};

fn kind(name: &str) -> (&'static str, String, &'static str) {
    let i = attach_kind_of(name);
    (i.kind.as_str(), i.label, i.extract.as_str())
}

#[test]
fn char_attach_kinds_kind_and_extract_strings_are_the_ts_strings() {
    let kinds = [
        (AttachKind::Pdf, "pdf"),
        (AttachKind::Word, "word"),
        (AttachKind::Sheet, "sheet"),
        (AttachKind::Slides, "slides"),
        (AttachKind::Markdown, "markdown"),
        (AttachKind::Text, "text"),
        (AttachKind::Code, "code"),
        (AttachKind::Data, "data"),
        (AttachKind::Web, "web"),
        (AttachKind::Image, "image"),
        (AttachKind::Other, "other"),
    ];
    for (k, s) in kinds {
        assert_eq!(k.as_str(), s);
    }
    let extracts = [
        (AttachExtract::Pdf, "pdf"),
        (AttachExtract::Docx, "docx"),
        (AttachExtract::Xlsx, "xlsx"),
        (AttachExtract::Pptx, "pptx"),
        (AttachExtract::Utf8, "utf8"),
        (AttachExtract::Image, "image"),
    ];
    for (e, s) in extracts {
        assert_eq!(e.as_str(), s);
    }
}

#[test]
fn char_attach_kinds_ext_table_has_49_entries_in_source_order() {
    let t = ext_table();
    assert_eq!(t.len(), 49);
    assert_eq!(
        t[0],
        ("pdf", AttachKind::Pdf, "PDF document", AttachExtract::Pdf)
    );
    assert_eq!(
        t[1],
        (
            "docx",
            AttachKind::Word,
            "Word document",
            AttachExtract::Docx
        )
    );
    assert_eq!(
        t[2],
        (
            "xlsx",
            AttachKind::Sheet,
            "Excel workbook",
            AttachExtract::Xlsx
        )
    );
    assert_eq!(
        t[3],
        (
            "csv",
            AttachKind::Sheet,
            "CSV spreadsheet",
            AttachExtract::Utf8
        )
    );
    assert_eq!(
        t[5],
        (
            "pptx",
            AttachKind::Slides,
            "PowerPoint presentation",
            AttachExtract::Pptx
        )
    );
    assert_eq!(
        t[48],
        ("gif", AttachKind::Image, "GIF image", AttachExtract::Image)
    );
}

#[test]
fn char_attach_kinds_ext_table_keys_are_lower_case_unique_and_dotless() {
    let t = ext_table();
    for (e, ..) in t {
        assert!(
            !e.is_empty() && !e.contains('.') && *e == e.to_lowercase(),
            "{e}"
        );
    }
    let mut keys: Vec<&str> = t.iter().map(|r| r.0).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), t.len());
}

#[test]
fn char_attach_kinds_only_images_use_the_image_extract_and_binary_formats_have_their_own() {
    for (e, k, _, x) in ext_table() {
        assert_eq!(*x == AttachExtract::Image, *k == AttachKind::Image, "{e}");
        if matches!(*e, "pdf" | "docx" | "xlsx" | "pptx") {
            assert_ne!(*x, AttachExtract::Utf8, "{e}");
        } else if *k != AttachKind::Image {
            assert_eq!(*x, AttachExtract::Utf8, "{e}");
        }
    }
}

#[test]
fn char_attach_kinds_refused_table_has_nine_entries_in_source_order() {
    let t = refused_table();
    assert_eq!(t.len(), 9);
    let keys: Vec<&str> = t.iter().map(|r| r.0).collect();
    assert_eq!(
        keys,
        ["doc", "xls", "ppt", "exe", "dll", "msi", "zip", "7z", "rar"]
    );
    assert_eq!(
        t[0].1,
        "Save it as .docx and add it again: the old Word format cannot be read safely."
    );
    assert_eq!(t[3].1, "Programs cannot be attached.");
    assert_eq!(
        t[8].1,
        "Archives cannot be attached: add the files inside it instead."
    );
}

#[test]
fn char_attach_kinds_tables_are_disjoint() {
    let known: Vec<&str> = ext_table().iter().map(|r| r.0).collect();
    for (e, _) in refused_table() {
        assert!(!known.contains(e), "{e}");
    }
}

#[test]
fn char_attach_kinds_limits() {
    assert_eq!(ATTACH_LIMITS.files, 10);
    assert_eq!(ATTACH_LIMITS.bytes, 25 * 1024 * 1024);
    assert_eq!(ATTACH_LIMITS.prompt_chars_per_file, 40_000);
    assert_eq!(ATTACH_LIMITS.prompt_chars_total, 120_000);
    assert_eq!(ATTACH_LIMITS.extract_chars, 4_000_000);
    assert_eq!(ATTACH_LIMITS.retention_days, 7);
    assert_eq!(ATTACH_LIMITS.folder_files, 25);
}

#[test]
fn char_attach_kinds_attach_ext_lowercases_and_strips_the_dot() {
    assert_eq!(attach_ext("report.PDF"), "pdf");
    assert_eq!(attach_ext("a.b.TXT"), "txt");
    assert_eq!(attach_ext("archive.tar.gz"), "gz");
    assert_eq!(attach_ext("x.TSX"), "tsx");
}

#[test]
fn char_attach_kinds_attach_ext_is_empty_without_a_real_extension() {
    for n in [
        "",
        "noext",
        ".bashrc",
        ".gitignore",
        "a.",
        "a..",
        "a.b.",
        ".",
        "..",
        "...",
        "a/b/.hidden",
    ] {
        assert_eq!(attach_ext(n), "", "{n:?}");
    }
}

#[test]
fn char_attach_kinds_attach_ext_uses_the_last_path_segment_for_either_separator() {
    assert_eq!(attach_ext("C:\\Users\\me\\Doc.PDF"), "pdf");
    assert_eq!(attach_ext("/home/u/notes.md"), "md");
    assert_eq!(attach_ext("dir.d/file"), "");
    assert_eq!(attach_ext("dir.d\\file"), "");
    assert_eq!(attach_ext("dir.pdf/file"), "");
    assert_eq!(attach_ext("dir.pdf\\"), "");
    assert_eq!(attach_ext("a b.c d"), "c d");
}

#[test]
fn char_attach_kinds_attach_ext_lowercases_unicode_like_js() {
    assert_eq!(attach_ext("x.\u{dc}X"), "\u{fc}x");
    assert_eq!(attach_ext("x.\u{130}"), "i\u{307}");
}

#[test]
fn char_attach_kinds_known_extension_maps_to_its_table_row() {
    assert_eq!(kind("a.pdf"), ("pdf", "PDF document".to_string(), "pdf"));
    assert_eq!(
        kind("a.DOCX"),
        ("word", "Word document".to_string(), "docx")
    );
    assert_eq!(
        kind("a.csv"),
        ("sheet", "CSV spreadsheet".to_string(), "utf8")
    );
    assert_eq!(
        kind("a.pptx"),
        ("slides", "PowerPoint presentation".to_string(), "pptx")
    );
    assert_eq!(
        kind("a.md"),
        ("markdown", "Markdown document".to_string(), "utf8")
    );
    assert_eq!(kind("a.log"), ("text", "Log file".to_string(), "utf8"));
    assert_eq!(kind("a.rs"), ("code", "Rust source".to_string(), "utf8"));
    assert_eq!(kind("a.json"), ("data", "JSON data".to_string(), "utf8"));
    assert_eq!(kind("a.svg"), ("web", "SVG drawing".to_string(), "utf8"));
    assert_eq!(kind("a.JPG"), ("image", "JPEG image".to_string(), "image"));
}

#[test]
fn char_attach_kinds_unknown_extension_is_other_with_a_dotted_label() {
    assert_eq!(kind("x.gz"), ("other", ".gz file".to_string(), "utf8"));
    assert_eq!(
        kind("x.UNKNOWN"),
        ("other", ".unknown file".to_string(), "utf8")
    );
    assert_eq!(
        kind("x.__proto__"),
        ("other", ".__proto__ file".to_string(), "utf8")
    );
    assert_eq!(
        kind("x.constructor"),
        ("other", ".constructor file".to_string(), "utf8")
    );
}

#[test]
fn char_attach_kinds_no_extension_is_other_with_the_plain_file_label() {
    for n in ["", "noext", ".bashrc", "a."] {
        assert_eq!(kind(n), ("other", "File".to_string(), "utf8"), "{n:?}");
    }
}

#[test]
fn char_attach_kinds_refused_extensions_are_kind_other_but_carry_a_refusal() {
    assert_eq!(kind("a.exe").0, "other");
    assert_eq!(
        attach_refusal("a.exe"),
        Some("Programs cannot be attached.")
    );
    assert_eq!(
        attach_refusal("A.ZIP"),
        Some("Archives cannot be attached: add the files inside it instead.")
    );
    assert_eq!(
        attach_refusal("a.7z"),
        Some("Archives cannot be attached: add the files inside it instead.")
    );
    assert_eq!(
        attach_refusal("a.msi"),
        Some("Installers cannot be attached.")
    );
    assert_eq!(
        attach_refusal("a.doc"),
        Some("Save it as .docx and add it again: the old Word format cannot be read safely.")
    );
}

#[test]
fn char_attach_kinds_refusal_is_none_for_accepted_unknown_and_extensionless_names() {
    for n in [
        "a.docx",
        "a.pdf",
        "a.gz",
        "noext",
        ".exe",
        "a.",
        "x.__proto__",
    ] {
        assert_eq!(attach_refusal(n), None, "{n:?}");
    }
}

#[test]
fn char_attach_kinds_format_bytes_below_one_kb_prints_the_number() {
    assert_eq!(format_bytes(0.0), "0 B");
    assert_eq!(format_bytes(1.0), "1 B");
    assert_eq!(format_bytes(812.0), "812 B");
    assert_eq!(format_bytes(1023.0), "1023 B");
}

#[test]
fn char_attach_kinds_format_bytes_non_integers_below_one_kb_print_like_js() {
    assert_eq!(format_bytes(1.5), "1.5 B");
    assert_eq!(format_bytes(0.5), "0.5 B");
    assert_eq!(format_bytes(1023.5), "1023.5 B");
}

#[test]
fn char_attach_kinds_format_bytes_negative_zero_prints_zero() {
    assert_eq!(format_bytes(-0.0), "0 B");
}

#[test]
fn char_attach_kinds_format_bytes_kb_has_one_decimal_below_10_kb_then_none() {
    assert_eq!(format_bytes(1024.0), "1.0 KB");
    assert_eq!(format_bytes(1025.0), "1.0 KB");
    assert_eq!(format_bytes(1536.0), "1.5 KB");
    assert_eq!(format_bytes(10239.0), "10.0 KB");
    assert_eq!(format_bytes(10240.0), "10 KB");
    assert_eq!(format_bytes(14540.0), "14 KB");
}

#[test]
fn char_attach_kinds_format_bytes_exact_ties_round_up_like_js_to_fixed() {
    assert_eq!(format_bytes(1280.0), "1.3 KB");
    assert_eq!(format_bytes(1792.0), "1.8 KB");
    assert_eq!(format_bytes(10752.0), "11 KB");
    assert_eq!(format_bytes(1_310_720.0), "1.3 MB");
}

#[test]
fn char_attach_kinds_format_bytes_the_kb_to_mb_boundary_stays_in_kb_until_one_mib() {
    assert_eq!(format_bytes(1_048_575.0), "1024 KB");
    assert_eq!(format_bytes(1_048_576.0), "1.0 MB");
    assert_eq!(format_bytes(26_214_400.0), "25.0 MB");
    assert_eq!(format_bytes(1_073_741_824.0), "1024.0 MB");
}

#[test]
fn char_attach_kinds_format_bytes_non_finite_or_negative_is_empty() {
    for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, -0.5] {
        assert_eq!(format_bytes(n), "", "{n}");
    }
}
