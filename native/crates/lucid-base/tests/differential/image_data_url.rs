// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use lucid_base::image_data_url::{
    ALLOWED_IMAGE_MIME, base64_bytes, is_allowed_image_mime, parse_image_data_url,
};
use serde_json::{Value, json};

#[test]
fn diff_image_data_url() {
    let fx = super::common::fixture();
    let fx = &fx["image_data_url"];
    assert_eq!(fx["constants"], json!(ALLOWED_IMAGE_MIME));
    let rows = |key: &str| fx[key].as_array().expect("fixture rows").iter();
    for row in rows("parse") {
        let url = row[0].as_str().expect("url");
        let got =
            parse_image_data_url(url).map(|p| json!({"mimeType": p.mime_type, "base64": p.base64}));
        assert_eq!(json!(got), row[1], "{url:?}");
    }
    for row in rows("allowed") {
        let mime = row[0].as_str().expect("mime");
        assert_eq!(Value::from(is_allowed_image_mime(mime)), row[1], "{mime:?}");
    }
    for row in rows("bytes") {
        let body = row[0].as_str().expect("body");
        assert_eq!(Value::from(base64_bytes(body)), row[1], "{body:?}");
    }
}
