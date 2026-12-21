// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

use serde_json::{Value, json};

/// `{"fs":{"readTextFile":false,"writeTextFile":false},"elicitation":{"form":{}}}`
pub fn acp_interactive_client_caps() -> Value {
    json!({"fs": {"readTextFile": false, "writeTextFile": false}, "elicitation": {"form": {}}})
}

/// TS `advertisesElicitationForm(caps: unknown)`: caps is an object with an "elicitation" key whose
/// value is a truthy object that has a "form" key.
pub fn advertises_elicitation_form(caps: &Value) -> bool {
    caps.get("elicitation")
        .and_then(Value::as_object)
        .is_some_and(|e| e.contains_key("form"))
}
