// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Differential cases from `diff/cases_model_roles.ts`. `heavy_role_model`: the allow-list denies `denied` and records
//! every model it was asked about. `write_model_roles_overlay` is a file write, covered in `tests/model_roles.rs`.
use std::cell::RefCell;

use lucid_models::model_roles::*;
use serde_json::{Value, json};

pub(crate) fn run(fx: &Value) {
    for (i, c) in fx["heavy_role_model"]
        .as_array()
        .expect("heavy_role_model cases")
        .iter()
        .enumerate()
    {
        let i_ = &c["in"];
        let denied: Vec<&str> = i_["denied"]
            .as_array()
            .expect("denied")
            .iter()
            .map(|d| d.as_str().expect("denied id"))
            .collect();
        let asked = RefCell::new(Vec::<String>::new());
        let allowed = |m: &str| {
            asked.borrow_mut().push(m.to_string());
            !denied.contains(&m)
        };
        let result = heavy_role_model(&HeavyRoleInput {
            chat_model: i_["chatModel"].as_str().expect("chatModel"),
            locked: i_["locked"].as_bool().expect("locked"),
            allowed: &allowed,
        });
        let got = json!({ "result": result, "asked": asked.into_inner() });
        assert_eq!(got, c["out"], "heavy_role_model case {i}: in {i_}");
    }
    for (i, c) in fx["model_roles_overlay_yaml"]
        .as_array()
        .expect("model_roles_overlay_yaml cases")
        .iter()
        .enumerate()
    {
        let got = json!(model_roles_overlay_yaml(c["in"].as_str()));
        assert_eq!(
            got, c["out"],
            "model_roles_overlay_yaml case {i}: in {}",
            c["in"]
        );
    }
}
