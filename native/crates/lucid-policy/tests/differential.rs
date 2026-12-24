// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//! Asserts the Rust port equals the TS output captured in fixtures/differential.json
//! (regenerate with `bun native/crates/lucid-policy/diff/gen.ts`).
#[path = "diff/account_policy.rs"]
mod account_policy;
#[path = "diff/common.rs"]
mod common;
#[path = "diff/egress_policy.rs"]
mod egress_policy;
#[path = "diff/exec_policy.rs"]
mod exec_policy;
#[path = "diff/gate_audit.rs"]
mod gate_audit;
#[path = "diff/incident_report.rs"]
mod incident_report;
#[path = "diff/judgment_policy.rs"]
mod judgment_policy;
#[path = "diff/lockdown_route.rs"]
mod lockdown_route;
#[path = "diff/managed_config.rs"]
mod managed_config;
#[path = "diff/network_whitelist.rs"]
mod network_whitelist;
#[path = "diff/sandbox_control.rs"]
mod sandbox_control;

use lucid_policy::json::Value;

const FIXTURE: &str = include_str!("fixtures/differential.json");

fn fixture() -> Value {
    Value::parse(FIXTURE).expect("fixture parses")
}

macro_rules! module_test {
    ($name:ident) => {
        #[test]
        fn $name() {
            let f = fixture();
            let m = common::get(&f, stringify!($name));
            $name::run(m);
        }
    };
}
module_test!(account_policy);
module_test!(egress_policy);
module_test!(exec_policy);
module_test!(gate_audit);
module_test!(incident_report);
module_test!(judgment_policy);
module_test!(lockdown_route);
module_test!(managed_config);
module_test!(network_whitelist);
module_test!(sandbox_control);
