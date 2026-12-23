// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Stills of the Preview tabs.

mod preview_fake;

use lucid_ui::areas::preview::Offer;
use preview_fake::{agent, offer, open, stills};

#[test]
fn stills_of_the_agent_badge() {
    stills("APPC-020", |h| {
        open(h, "/home/n/project/mine.md");
        agent(h, "/home/n/project/agent.md");
    });
}

#[test]
fn stills_of_the_ask_lucid_tab() {
    stills("APPC-026", |h| {
        offer(
            h,
            Offer::AskLucid {
                path: "/home/n/project/chart.png".to_owned(),
            },
        );
    });
}
