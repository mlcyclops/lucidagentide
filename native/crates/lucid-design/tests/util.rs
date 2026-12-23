// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `util.ts` has no TypeScript test; one case per branch of the source.

use lucid_design::util::{ByteWriter, clean_text, is_plain_record, is_valid_id};
use serde_json::json;

#[test]
fn ids_are_short_ascii_and_never_prototype_keys() {
    for id in ["a", "r1", "A-b_9", &"x".repeat(64), "toString"] {
        assert!(is_valid_id(id), "{id}");
    }
    for id in [
        "",
        &"x".repeat(65),
        "bad id",
        "é",
        "a.b",
        "__proto__",
        "constructor",
        "prototype",
    ] {
        assert!(!is_valid_id(id), "{id}");
    }
}

#[test]
fn clean_text_strips_hidden_characters() {
    let dirty = "a\u{0}\u{1f}\u{7f}\u{80}\u{9f}\u{200b}\u{200f}\u{202a}\u{202e}\u{2066}\u{2069}\u{2028}\u{2029}\u{feff}b";
    assert_eq!(clean_text(dirty, 200), "ab");
    assert_eq!(
        clean_text("a \u{a0}\u{2065}\u{206a}b", 200),
        "a \u{a0}\u{2065}\u{206a}b"
    );
}

#[test]
fn clean_text_caps_utf16_units_without_splitting_a_pair() {
    assert_eq!(clean_text("abcdef", 3), "abc");
    assert_eq!(clean_text("ab😀c", 3), "ab");
    assert_eq!(clean_text("ab😀c", 4), "ab😀");
    assert_eq!(clean_text("éé", 1), "é");
    assert_eq!(clean_text("x", 0), "");
}

#[test]
fn plain_records_refuse_prototype_keys() {
    assert!(is_plain_record(&json!({"a": 1})).is_some());
    for v in [
        json!(null),
        json!([1]),
        json!("x"),
        json!({"__proto__": 1}),
        json!({"a": 1, "constructor": 2}),
        json!({"prototype": {}}),
    ] {
        assert!(is_plain_record(&v).is_none(), "{v}");
    }
}

#[test]
fn byte_writer_writes_big_and_little_endian_and_patches() {
    let mut w = ByteWriter::default();
    w.u8(0xff);
    w.u16be(0x0102);
    w.u16le(0x0102);
    w.i16be(-2);
    w.u32be(0x0102_0304);
    w.i32be(-1);
    w.u64be(0x0001_0000_0002);
    w.bytes(&[9, 8]);
    w.ascii("A€");
    assert_eq!(
        w.as_slice(),
        [
            0xff, 1, 2, 2, 1, 0xff, 0xfe, 1, 2, 3, 4, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 1, 0, 0, 0,
            2, 9, 8, b'A', 0xac
        ]
    );
    assert_eq!(w.len(), 27);
    w.patch_u32be(0, 0xAABB_CCDD);
    w.patch_u64be(4, 0x0000_0003_0000_0004);
    let out = w.finish();
    assert_eq!(out[..4], [0xAA, 0xBB, 0xCC, 0xDD]);
    assert_eq!(out[4..12], [0, 0, 0, 3, 0, 0, 0, 4]);
}
