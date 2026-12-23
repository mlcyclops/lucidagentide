// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! The classification of an address as public or not (`blockedAddress`).

use lucid_policy::address::blocked_address;

#[test]
fn ipv4_inside_the_local_translation_prefix_and_the_translated_form_is_not_public() {
    for ip in [
        "64:ff9b:1::a01:203",
        "64:ff9b:1::5db8:d70e",
        "::ffff:0:a01:203",
        "::ffff:0:a9fe:a9fe",
    ] {
        assert_eq!(blocked_address(ip), Some("a reserved address"), "{ip}");
    }
    assert_eq!(blocked_address("::ffff:5db8:d70e"), None, "IPv4-mapped");
    assert_eq!(blocked_address("64:ff9b::5db8:d70e"), None, "NAT64");
}
