// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Stills of the "Preview unavailable" toast.

mod preview_fake;

use lucid_ui::areas::preview::Offer;
use preview_fake::{offer, stills_over};

#[test]
fn stills_of_a_requested_blank_file() {
    stills_over(
        "APPB-506",
        |_| {},
        |h| {
            offer(
                h,
                Offer::Agent {
                    path: "/home/n/project/blank.md".to_owned(),
                    requested: true,
                },
            );
            h.run_steps(30);
        },
    );
}
