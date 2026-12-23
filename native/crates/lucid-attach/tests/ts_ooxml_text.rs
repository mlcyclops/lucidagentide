// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/ooxml_text.test.ts`: Word, Excel and `PowerPoint` text from tiny packages built in the test, and
//! the ZIP bomb and malformed-input guards.

#[path = "support/zip.rs"]
mod zip_support;

use lucid_attach::ooxml_text::{
    OOXML_LIMITS, OoxmlFormat, OoxmlLimits, OoxmlText, column_index, decode_xml_entities,
    extract_ooxml_text, resolve_part_path,
};
use zip_support::{first_central, pkg, zip};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

fn extract(format: OoxmlFormat, data: &[u8]) -> OoxmlText {
    extract_ooxml_text(format, data, &OOXML_LIMITS).expect("readable package")
}

fn refusal_with(data: &[u8], limits: &OoxmlLimits) -> String {
    extract_ooxml_text(OoxmlFormat::Docx, data, limits)
        .expect_err("refused")
        .to_string()
}

fn refusal(data: &[u8]) -> String {
    refusal_with(data, &OOXML_LIMITS)
}

fn has(message: &str, part: &str) {
    assert!(message.contains(part), "{message:?} lacks {part:?}");
}

#[test]
fn ts_ooxml_text_docx_paragraphs_runs_tabs_breaks_and_entities_tab_stops_are_not_characters() {
    let doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document {W}><w:body>
<w:p><w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> world &amp; co</w:t></w:r></w:p>
<w:p><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t><w:br/><w:t>C &#x263A;</w:t></w:r></w:p>
<!-- a comment with <w:t>hidden</w:t> -->
<w:p><w:r><w:delText>deleted</w:delText><w:t>kept</w:t></w:r></w:p>
</w:body></w:document>"#
    );
    let data = pkg(&[
        ("[Content_Types].xml", "<Types/>"),
        ("word/document.xml", &doc),
    ]);
    assert_eq!(
        extract(OoxmlFormat::Docx, &data).text,
        "Hello world & co\nA\tB\nC \u{263A}\nkept"
    );
}

#[test]
fn ts_ooxml_text_docx_a_package_without_word_document_xml_throws() {
    has(
        &refusal(&pkg(&[("word/other.xml", "<x/>")])),
        "word/document.xml",
    );
}

#[test]
fn ts_ooxml_text_docx_broken_xml_and_unknown_entities_throw() {
    let open = format!("<w:document {W}><w:p><w:t>open<w:t");
    has(
        &refusal(&pkg(&[("word/document.xml", &open)])),
        "unterminated",
    );
    let nbsp = format!("<w:document {W}><w:p><w:r><w:t>&nbsp;</w:t></w:r></w:p></w:document>");
    has(
        &refusal(&pkg(&[("word/document.xml", &nbsp)])),
        "unknown XML entity",
    );
}

#[test]
fn ts_ooxml_text_docx_a_doctype_is_refused_a_gt_inside_an_attribute_value_is_not_the_end_of_the_tag()
 {
    let bomb = format!(
        r#"<!DOCTYPE lol [<!ENTITY a "aaaa">]><w:document {W}><w:p><w:r><w:t>&a;</w:t></w:r></w:p></w:document>"#
    );
    has(&refusal(&pkg(&[("word/document.xml", &bomb)])), "DOCTYPE");
    let quoted = format!(
        r#"<w:document {W}><w:p w:note="a > b"><w:r><w:t>kept</w:t></w:r></w:p></w:document>"#
    );
    let data = pkg(&[("word/document.xml", &quoted)]);
    assert_eq!(extract(OoxmlFormat::Docx, &data).text, "kept");
}

#[test]
fn ts_ooxml_text_docx_not_a_zip_throws() {
    has(&refusal(b"this is plain text, not a package"), "not a ZIP");
}

const WORKBOOK: &str = r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>
<sheet name="Summary" sheetId="2" r:id="rId2"/><sheet name="Data &amp; More" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const RELS: &str = r#"<Relationships>
<Relationship Id="rId1" Type="ws" Target="worksheets/sheet1.xml"/>
<Relationship Id="rId2" Type="ws" Target="/xl/worksheets/sheet2.xml"/>
<Relationship Id="rId9" Type="link" Target="https://example.invalid/x" TargetMode="External"/></Relationships>"#;
const SHARED: &str = "<sst><si><t>Name</t></si><si><r><t>Ri</t></r><r><t>ch</t></r><rPh><t>phonetic</t></rPh></si></sst>";
const SHEET1: &str = r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="inlineStr"><is><t>inline</t></is></c></row>
<row r="2"><c r="A2" t="s"><v>1</v></c><c r="B2"><v>42.5</v></c><c r="C2" t="b"><v>1</v></c></row>
</sheetData></worksheet>"#;
const SHEET2: &str = r#"<worksheet><sheetData><row r="1"><c r="B1" t="str"><v>total</v></c></row></sheetData></worksheet>"#;

#[test]
fn ts_ooxml_text_xlsx_sheets_in_workbook_order_shared_and_inline_strings_numbers_booleans_and_gaps()
{
    let data = pkg(&[
        ("xl/workbook.xml", WORKBOOK),
        ("xl/_rels/workbook.xml.rels", RELS),
        ("xl/sharedStrings.xml", SHARED),
        ("xl/worksheets/sheet1.xml", SHEET1),
        ("xl/worksheets/sheet2.xml", SHEET2),
    ]);
    let r = extract(OoxmlFormat::Xlsx, &data);
    assert_eq!(r.parts, 2);
    assert_eq!(
        r.text,
        "Sheet: Summary\n\ttotal\n\nSheet: Data & More\nName\t\tinline\nRich\t42.5\tTRUE"
    );
}

#[test]
fn ts_ooxml_text_xlsx_without_a_workbook_the_sheets_are_read_in_numeric_order() {
    let first = SHEET2.replace("total", "first");
    let data = pkg(&[
        ("xl/worksheets/sheet10.xml", SHEET2),
        ("xl/worksheets/sheet2.xml", &first),
    ]);
    assert_eq!(
        extract(OoxmlFormat::Xlsx, &data).text,
        "Sheet: Sheet 1\n\tfirst\n\nSheet: Sheet 2\n\ttotal"
    );
}

#[test]
fn ts_ooxml_text_xlsx_a_cell_that_names_a_missing_shared_string_throws() {
    let bad = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>7</v></c></row></sheetData></worksheet>"#;
    let data = pkg(&[
        ("xl/sharedStrings.xml", SHARED),
        ("xl/worksheets/sheet1.xml", bad),
    ]);
    let e = extract_ooxml_text(OoxmlFormat::Xlsx, &data, &OOXML_LIMITS).expect_err("refused");
    has(&e.to_string(), "shared string 7");
}

#[test]
fn ts_ooxml_text_pptx_slides_in_presentation_order_one_line_per_paragraph() {
    let pres = r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId id="257" r:id="rId3"/><p:sldId id="256" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
    let rels = r#"<Relationships><Relationship Id="rId2" Target="slides/slide1.xml"/><Relationship Id="rId3" Target="slides/slide2.xml"/></Relationships>"#;
    let slide = |a: &str, b: &str| {
        format!(
            r#"<p:sld xmlns:a="a" xmlns:p="p"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{a}</a:t></a:r></a:p><a:p/><a:p><a:r><a:t>{b}</a:t></a:r><a:br/><a:r><a:t>more</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        )
    };
    let data = pkg(&[
        ("ppt/presentation.xml", pres),
        ("ppt/_rels/presentation.xml.rels", rels),
        ("ppt/slides/slide1.xml", &slide("One", "first body")),
        ("ppt/slides/slide2.xml", &slide("Two", "second body")),
    ]);
    let r = extract(OoxmlFormat::Pptx, &data);
    assert_eq!(r.parts, 2);
    assert_eq!(
        r.text,
        "Slide 1\nTwo\nsecond body\nmore\n\nSlide 2\nOne\nfirst body\nmore"
    );
}

#[test]
fn ts_ooxml_text_guards_a_zip_bomb_throws_before_it_is_inflated() {
    let zeros = vec![0u8; 4 * 1024 * 1024]; // deflates about 1000 to 1
    has(&refusal(&zip(&[("word/document.xml", &zeros)])), "ZIP bomb");
}

#[test]
fn ts_ooxml_text_guards_entry_count_per_entry_size_total_size_and_character_budgets() {
    let names: Vec<String> = (0..6).map(|i| format!("x{i}.xml")).collect();
    let many: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "<x/>")).collect();
    let limits = OoxmlLimits {
        max_entries: 5,
        ..OOXML_LIMITS
    };
    has(
        &refusal_with(&pkg(&many), &limits),
        "more than the 5 allowed",
    );
    let doc = format!(
        "<w:document {W}><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:document>",
        "a".repeat(200)
    );
    let data = pkg(&[("word/document.xml", &doc)]);
    let cases = [
        (
            OoxmlLimits {
                max_entry_bytes: 100,
                ..OOXML_LIMITS
            },
            "larger than 100 bytes",
        ),
        (
            OoxmlLimits {
                max_total_bytes: 100,
                ..OOXML_LIMITS
            },
            "inflates past",
        ),
        (
            OoxmlLimits {
                max_chars: 50,
                ..OOXML_LIMITS
            },
            "more than 50 characters",
        ),
    ];
    for (limits, message) in cases {
        has(&refusal_with(&data, &limits), message);
    }
}

#[test]
fn ts_ooxml_text_guards_a_part_whose_declared_size_lies_is_refused() {
    let doc = format!(
        "<w:document {W}><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:document>",
        "lie ".repeat(100)
    );
    let mut data = pkg(&[("word/document.xml", &doc)]);
    // Shrink the uncompressed size in the central directory: inflating past it must fail, never truncate quietly.
    let at = first_central(&data) + 24;
    let size = u32::from_le_bytes(data[at..at + 4].try_into().expect("four bytes"));
    data[at..at + 4].copy_from_slice(&(size - 10).to_le_bytes());
    has(&refusal(&data), "could not be inflated");
}

#[test]
fn ts_ooxml_text_guards_encrypted_entries_are_refused() {
    let doc = format!("<w:document {W}/>");
    let mut data = pkg(&[("word/document.xml", &doc)]);
    let at = first_central(&data) + 8;
    data[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
    has(&refusal(&data), "encrypted");
}

#[test]
fn ts_ooxml_text_helpers_decode_xml_entities() {
    assert_eq!(
        decode_xml_entities("a &lt;b&gt; &quot;c&quot; &apos;d&apos; &#65;&#x42;")
            .expect("known entities"),
        "a <b> \"c\" 'd' AB"
    );
    let bare = decode_xml_entities("fish & chips").expect_err("bare");
    has(&bare.to_string(), "bare &");
    let surrogate = decode_xml_entities("&#xD800;").expect_err("surrogate");
    has(&surrogate.to_string(), "invalid character reference");
}

#[test]
fn ts_ooxml_text_helpers_column_index() {
    assert_eq!(column_index("A"), Some(0));
    assert_eq!(column_index("Z"), Some(25));
    assert_eq!(column_index("AA"), Some(26));
    assert_eq!(column_index("XFD"), Some(16383));
    assert_eq!(column_index("1"), None);
}

#[test]
fn ts_ooxml_text_helpers_resolve_part_path_stays_inside_the_package() {
    let ok = |base, target| resolve_part_path(base, target).expect("inside");
    assert_eq!(
        ok("xl", "worksheets/sheet1.xml"),
        "xl/worksheets/sheet1.xml"
    );
    assert_eq!(
        ok("xl", "/xl/worksheets/sheet2.xml"),
        "xl/worksheets/sheet2.xml"
    );
    assert_eq!(ok("ppt/slides", "../media/a.png"), "ppt/media/a.png");
    let e = resolve_part_path("xl", "../../etc/passwd").expect_err("escapes");
    has(&e.to_string(), "leaves the package");
}
