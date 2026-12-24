// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! TLDR on a command approval.

mod chat_fake;
mod chat_flow_fake;
mod lockdown_off;

use chat_flow_fake::*;

#[test]
fn tldr_explains_a_command_once_and_says_why_when_it_cannot() {
    let ask = r#"{"type":"permission","id":"c","tool":"bash","exec":true,"detail":"rm -rf build","options":[{"optionId":"ok","name":"Run once","kind":"allow"}]}"#;
    let engine = running(&[ask])
        .on(
            "/api/explain",
            Ok(r#"{"ok":false,"data":{"ok":false,"error":"CUI lockdown: no."},"error":"CUI lockdown: no."}"#),
        )
        .on(
            "/api/explain",
            Ok(r#"{"ok":true,"data":{"ok":true,"text":"Deletes the build folder.","model":"haiku"}}"#),
        );
    let mut h = chat(&engine);
    send(&mut h, "clean");
    click(&mut h, "TLDR");
    assert!(has(&h, "CUI lockdown: no."));
    click(&mut h, "TLDR");
    assert!(has(&h, "Deletes the build folder."));
    assert!(has(&h, "explained by haiku"));
    click(&mut h, "TLDR");
    assert!(!has(&h, "Deletes the build folder."), "hidden");
    click(&mut h, "TLDR");
    assert!(has(&h, "Deletes the build folder."));
    assert_eq!(
        engine.bodies("/api/explain"),
        [r#"{"command":"rm -rf build"}"#; 2]
    );
    assert_eq!(
        engine.bodies("/api/chat/permission"),
        [""; 0],
        "asks nothing else"
    );
}
