// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `desktop/renderer/image_data_url.ts` is tested through `composer_attachments.test.ts`: its
//! four image-data-URL tests are ported here, then characterization tests of each branch.

use lucid_base::image_data_url::{
    ALLOWED_IMAGE_MIME, ImageDataUrl, base64_bytes, is_allowed_image_mime, parse_image_data_url,
};

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";

fn mime(url: &str) -> Option<&'static str> {
    parse_image_data_url(url).map(|p| p.mime_type)
}

#[test]
fn ts_composer_attachments_accepts_png_jpeg_webp_gif_normalizes_image_jpg_image_jpeg() {
    assert_eq!(
        parse_image_data_url(PNG),
        Some(ImageDataUrl {
            mime_type: "image/png",
            base64: "iVBORw0KGgoAAAANSUhEUg=="
        })
    );
    assert_eq!(mime("data:image/jpg;base64,QUJD"), Some("image/jpeg"));
    assert_eq!(mime("data:image/webp;base64,QUJD"), Some("image/webp"));
}

#[test]
fn ts_composer_attachments_rejects_non_image_malformed_or_non_base64_data_urls_fail_closed() {
    for bad in [
        "data:text/html;base64,QUJD",
        "data:image/svg+xml;base64,QUJD",
        "https://x/y.png",
        "data:image/png;base64,\"><script>",
    ] {
        assert_eq!(parse_image_data_url(bad), None, "{bad}");
    }
}

#[test]
fn ts_composer_attachments_isallowedimagemime_is_case_insensitive_over_the_allowlist() {
    assert!(is_allowed_image_mime("IMAGE/PNG"));
    assert!(!is_allowed_image_mime("image/svg+xml"));
}

#[test]
fn ts_composer_attachments_base64bytes_approximates_the_decoded_size() {
    assert_eq!(base64_bytes("QUJD"), 3);
    assert_eq!(base64_bytes("QQ=="), 1);
}

#[test]
fn char_image_data_url_case_and_js_whitespace_are_ignored_around_the_url() {
    for url in [
        "  DATA:IMAGE/GIF;BASE64,QUJD\n",
        "\u{feff}\u{a0}data:image/gif;base64,QUJD\u{2028}",
    ] {
        assert_eq!(mime(url), Some("image/gif"), "{url:?}");
    }
    // NEL is not JavaScript whitespace.
    assert_eq!(mime("\u{85}data:image/gif;base64,QUJD"), None);
}

#[test]
fn char_image_data_url_every_part_of_the_shape_is_required() {
    for bad in [
        "",
        "data:",
        "data:image/png",
        "data:image/png;base64,",
        "data:image/png,QUJD",
        "data:image/png;charset=utf-8;base64,QUJD",
        "data:image/png;base64;QUJD",
        "data:image/png;base64,QU JD",
        "data:image/png;base64,QUJD_-",
        "data:image/png;base64,QUJD,QUJD",
        "xdata:image/png;base64,QUJD",
        "data:\u{e9}mage/png;base64,QUJD",
        "dat\u{e9}:image/png;base64,QUJD",
    ] {
        assert_eq!(parse_image_data_url(bad), None, "{bad:?}");
    }
}

#[test]
fn char_image_data_url_the_allowlist_holds_the_normalized_names_only() {
    for ok in ALLOWED_IMAGE_MIME {
        assert!(is_allowed_image_mime(ok), "{ok}");
    }
    assert!(!is_allowed_image_mime("image/jpg"));
    assert!(!is_allowed_image_mime(""));
    assert!(!is_allowed_image_mime(" image/png"));
}

#[test]
fn char_image_data_url_base64_bytes_counts_utf16_units_and_never_goes_below_zero() {
    assert_eq!(base64_bytes(""), 0);
    assert_eq!(base64_bytes("="), 0);
    assert_eq!(base64_bytes("=="), 0);
    assert_eq!(base64_bytes("QUI="), 2);
    // Four UTF-16 units in twelve UTF-8 bytes.
    assert_eq!(base64_bytes("\u{20ac}\u{20ac}\u{20ac}\u{20ac}"), 3);
}
