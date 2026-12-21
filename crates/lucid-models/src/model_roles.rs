// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use std::io;
use std::path::Path;

pub const GEMINI_HEAVY_MODEL: &str = "google/gemini-4-argon";
pub const GEMINI_HEAVY_ROLES: [&str; 3] = ["slow", "plan", "task"];

pub struct HeavyRoleInput<'a> {
    pub chat_model: &'a str,
    pub locked: bool,
    pub allowed: &'a dyn Fn(&str) -> bool,
}

pub fn heavy_role_model(i: &HeavyRoleInput) -> Option<&'static str> {
    todo!()
}

pub fn model_roles_overlay_yaml(heavy: Option<&str>) -> String {
    todo!()
}

pub fn write_model_roles_overlay(path: &Path, heavy: Option<&str>) -> io::Result<()> {
    todo!()
}
