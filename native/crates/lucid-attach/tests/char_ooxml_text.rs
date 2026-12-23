// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Branches of `desktop/ooxml_text.ts` its own tests do not reach: hostile archives and markup corners.

#[path = "support/zip.rs"]
mod zip_support;

use lucid_attach::ooxml_text::{
    BoundedZip, OOXML_LIMITS, OoxmlFormat, OoxmlLimits, extract_ooxml_text, xml_attrs,
};
use zip_support::{first_central, pkg, zip};

const DOC: &str = "<w:document><w:p><w:r><w:t>body text that deflates, deflates, deflates, deflates</w:t></w:r></w:p></w:document>";

fn refusal(format: OoxmlFormat, data: &[u8]) -> String {
    extract_ooxml_text(format, data, &OOXML_LIMITS)
        .expect_err("refused")
        .to_string()
}

fn docx(doc: &str) -> String {
    refusal(OoxmlFormat::Docx, &pkg(&[("word/document.xml", doc)]))
}

fn has(message: &str, part: &str) {
    assert!(message.contains(part), "{message:?} lacks {part:?}");
}

/// The good package with `bytes` written at `at`, counted from the first central header.
fn patched(at: usize, bytes: &[u8]) -> Vec<u8> {
    let mut data = pkg(&[("word/document.xml", DOC)]);
    let at = first_central(&data) + at;
    data[at..at + bytes.len()].copy_from_slice(bytes);
    data
}

#[test]
fn char_ooxml_text_every_truncation_of_an_archive_is_refused() {
    let data = pkg(&[("word/document.xml", DOC)]);
    assert!(extract_ooxml_text(OoxmlFormat::Docx, &data, &OOXML_LIMITS).is_ok());
    for len in 0..data.len() {
        has(&refusal(OoxmlFormat::Docx, &data[..len]), "not a ZIP file");
    }
    // The tail alone keeps the end record, whose directory then points past what is left.
    for skip in 1..data.len() - 22 {
        assert!(
            extract_ooxml_text(OoxmlFormat::Docx, &data[skip..], &OOXML_LIMITS).is_err(),
            "tail from {skip}"
        );
    }
}

#[test]
fn char_ooxml_text_a_deflate_stream_cut_short_is_refused() {
    // The compressed size shrinks, so the stream never ends.
    let data = pkg(&[("word/document.xml", DOC)]);
    let at = first_central(&data) + 20;
    let comp = u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"));
    let cut = patched(20, &(comp - 3).to_le_bytes());
    has(&refusal(OoxmlFormat::Docx, &cut), "could not be inflated");
}

#[test]
fn char_ooxml_text_a_declared_size_larger_than_the_stream_is_refused() {
    let data = patched(
        24,
        &(u32::try_from(DOC.len()).expect("small") + 1).to_le_bytes(),
    );
    has(&refusal(OoxmlFormat::Docx, &data), "not the declared");
}

#[test]
fn char_ooxml_text_directory_fields_that_cannot_be_trusted_are_refused() {
    has(
        &refusal(OoxmlFormat::Docx, &patched(10, &12u16.to_le_bytes())),
        "unsupported compression method (12)",
    );
    for at in [20, 24, 42] {
        has(
            &refusal(OoxmlFormat::Docx, &patched(at, &[0xff; 4])),
            "ZIP64",
        );
    }
    has(
        &refusal(OoxmlFormat::Docx, &patched(28, &u16::MAX.to_le_bytes())),
        "directory is corrupt",
    );
    has(
        &refusal(OoxmlFormat::Docx, &patched(0, &[0; 4])),
        "directory is corrupt",
    );
    has(
        &refusal(OoxmlFormat::Docx, &patched(42, &9u32.to_le_bytes())),
        "local header of word/document.xml is corrupt",
    );
    has(
        &refusal(
            OoxmlFormat::Docx,
            &patched(20, &0x0010_0000u32.to_le_bytes()),
        ),
        "runs past the end",
    );
}

#[test]
fn char_ooxml_text_end_record_fields_are_checked() {
    let good = pkg(&[("word/document.xml", DOC)]);
    let eocd = good.len() - 22;
    let with = |at: usize, bytes: &[u8]| {
        let mut data = good.clone();
        data[eocd + at..eocd + at + bytes.len()].copy_from_slice(bytes);
        refusal(OoxmlFormat::Docx, &data)
    };
    has(&with(4, &[1, 0]), "multi-part");
    has(&with(6, &[1, 0]), "multi-part");
    has(&with(10, &[0xff; 2]), "ZIP64");
    has(&with(12, &[0xff; 4]), "ZIP64");
    has(&with(16, &[0xff; 4]), "ZIP64");
    has(&with(12, &0x7fff_fffeu32.to_le_bytes()), "out of bounds");
    has(&with(10, &[2, 0]), "directory is corrupt");
}

#[test]
fn char_ooxml_text_two_parts_with_one_name_are_refused() {
    let data = pkg(&[("word/document.xml", DOC), ("word/document.xml", DOC)]);
    has(&refusal(OoxmlFormat::Docx, &data), "two parts named");
}

#[test]
fn char_ooxml_text_the_total_budget_counts_every_read() {
    let data = pkg(&[("a.xml", DOC)]);
    let limits = OoxmlLimits {
        max_total_bytes: u64::try_from(DOC.len() * 2).expect("small"),
        ..OOXML_LIMITS
    };
    let mut z = BoundedZip::new(&data, limits).expect("directory");
    for _ in 0..2 {
        assert_eq!(z.read_xml("a.xml").expect("within budget"), DOC);
    }
    has(
        &z.read("a.xml").expect_err("past budget").to_string(),
        "inflates past",
    );
    assert_eq!(z.names().collect::<Vec<_>>(), ["a.xml"]);
    assert!(z.has("a.xml") && !z.has("b.xml"));
}

#[test]
fn char_ooxml_text_xml_must_be_utf8_and_a_leading_bom_is_dropped() {
    let data = zip(&[("word/document.xml", b"<w:p>\xff</w:p>")]);
    has(&refusal(OoxmlFormat::Docx, &data), "is not UTF-8");
    let data = pkg(&[("a.xml", "\u{feff}<a/>")]);
    let mut z = BoundedZip::new(&data, OOXML_LIMITS).expect("directory");
    assert_eq!(z.read_xml("a.xml").expect("utf-8"), "<a/>");
}

#[test]
fn char_ooxml_text_unterminated_and_malformed_constructs_are_refused() {
    has(&docx("<!-- x"), "unterminated XML comment");
    has(&docx("<![CDATA[ x"), "unterminated CDATA");
    has(&docx("<?xml "), "unterminated XML declaration");
    has(&docx("<a b=\">"), "unterminated XML tag");
    has(&docx("< a>"), "malformed XML tag");
    has(&docx("<>"), "malformed XML tag");
    has(
        &docx("<a t='&bogus;'/><w:t>x</w:t>&#0;"),
        "invalid character reference",
    );
}

#[test]
fn char_ooxml_text_cdata_is_text_and_is_not_entity_decoded() {
    let data = pkg(&[(
        "word/document.xml",
        "<w:p><w:t><![CDATA[a &amp; <b>]]></w:t><w:cr/><w:t/><w:t>c</w:t></w:p>",
    )]);
    let r = extract_ooxml_text(OoxmlFormat::Docx, &data, &OOXML_LIMITS).expect("cdata");
    assert_eq!(r.text, "a &amp; <b>\nc");
}

#[test]
fn char_ooxml_text_attributes_take_either_quote_and_skip_what_is_not_one() {
    let a = xml_attrs(" x = 'a \"b\"' junk y=\"&lt;\" z= w=1 x='last'").expect("attrs");
    let mut got: Vec<(&str, &str)> = a.iter().map(|(&k, v)| (k, &**v)).collect();
    got.sort_unstable();
    assert_eq!(got, [("x", "last"), ("y", "<")]);
}

fn sheet(cells: &str) -> Vec<u8> {
    let xml = format!("<worksheet><sheetData>{cells}</sheetData></worksheet>");
    pkg(&[
        (
            "xl/sharedStrings.xml",
            "<sst><si><t>zero</t></si><si/></sst>",
        ),
        ("xl/worksheets/sheet1.xml", &xml),
    ])
}

#[test]
fn char_ooxml_text_cells_follow_the_ts_number_and_position_rules() {
    let text = |cells: &str| {
        extract_ooxml_text(OoxmlFormat::Xlsx, &sheet(cells), &OOXML_LIMITS)
            .expect("sheet")
            .text
    };
    // Number("") is 0 and Number("0x1") is 1, as in the TS.
    assert_eq!(
        text("<row><c t='s'></c><c t='s'><v>0x1</v></c><c t='s'><v> 0e0 </v></c></row>"),
        "Sheet: Sheet 1\nzero\t\tzero"
    );
    // A column already passed moves to the next free one; empty rows keep their line.
    assert_eq!(
        text(
            "<row><c r='B1'><v>a\tb\r\nc</v></c><c r='A1'><v>d</v></c></row><row/><row><c><v/></c></row>"
        ),
        "Sheet: Sheet 1\n\ta b c\td\n\n"
    );
    assert_eq!(
        text("<row><c t='b'><v>maybe</v></c></row>"),
        "Sheet: Sheet 1\nmaybe"
    );
    for bad in ["-1", "1.5", "nan", "inf", "Infinity", "two"] {
        let data = sheet(&format!("<row><c t='s'><v>{bad}</v></c></row>"));
        has(&refusal(OoxmlFormat::Xlsx, &data), "which does not exist");
    }
    for bad in ["1", "ABCD1", "XFE1"] {
        let data = sheet(&format!("<row><c r='{bad}'/></row>"));
        has(&refusal(OoxmlFormat::Xlsx, &data), "out of range");
    }
}

#[test]
fn char_ooxml_text_one_huge_shared_string_repeated_across_a_row_is_refused_not_built() {
    let shared = format!("<sst><si><t>{}</t></si></sst>", "ab".repeat(400_000));
    let cells = "<c t='s'><v>0</v></c>".repeat(16_000);
    let xml = format!("<worksheet><sheetData><row>{cells}</row></sheetData></worksheet>");
    let data = pkg(&[
        ("xl/sharedStrings.xml", &shared),
        ("xl/worksheets/sheet1.xml", &xml),
    ]);
    // 16,000 copies of 800,000 characters would be 12.8 GB.
    has(
        &refusal(OoxmlFormat::Xlsx, &data),
        "more than 4000000 characters",
    );
}

#[test]
fn char_ooxml_text_character_budgets_count_utf16_units() {
    let data = pkg(&[("word/document.xml", "<w:t>\u{1F600}\u{1F600}</w:t>")]);
    let with = |max_chars| {
        let limits = OoxmlLimits {
            max_chars,
            ..OOXML_LIMITS
        };
        extract_ooxml_text(OoxmlFormat::Docx, &data, &limits)
    };
    assert!(with(4).is_ok());
    assert!(with(3).is_err());
}

#[test]
fn char_ooxml_text_debug_output_does_not_print_the_document() {
    let data = pkg(&[("word/document.xml", "<w:t>SECRET</w:t>")]);
    let r = extract_ooxml_text(OoxmlFormat::Docx, &data, &OOXML_LIMITS).expect("docx");
    assert!(!format!("{r:?}").contains("SECRET"));
    let z = BoundedZip::new(&data, OOXML_LIMITS).expect("directory");
    let shown = format!("{z:?}");
    assert!(
        !shown.contains("SECRET") && !shown.contains("83, 69, 67"),
        "{shown}"
    );
}
