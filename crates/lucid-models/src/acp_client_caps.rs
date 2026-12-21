// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use serde_json::Value;

/// `{"fs":{"readTextFile":false,"writeTextFile":false},"elicitation":{"form":{}}}`
pub fn acp_interactive_client_caps() -> Value {
    todo!()
}

/// TS `advertisesElicitationForm(caps: unknown)`: caps is an object with an "elicitation" key whose
/// value is a truthy object that has a "form" key.
pub fn advertises_elicitation_form(caps: &Value) -> bool {
    todo!()
}
