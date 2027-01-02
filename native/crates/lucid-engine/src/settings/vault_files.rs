// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `/api/vault/env/*`, the `.env` of the workspace and the vault (`desktop/vault_env_routes.ts`), and
//! `/api/vault/destinations*`, `push` and `pull`, the organization's own stores (`desktop/vault_dest_routes.ts`).

use hyper::StatusCode;
use lucid_base::addon_seam::connector_status;
use lucid_features::vault_destinations::DestinationError;
use lucid_features::vault_env_import::{
    DEFAULT_ENV_FILE, DEFAULT_MINUTES, EnvFileError, EnvImportOptions,
};
use lucid_settings::change::Object;
use serde_json::{Value, json};

use super::vault::{bad, cut, fail, members, ok, word};
use super::{Answer, Asked, Opened, Routed, SettingsGroup};

/// The elements of the list `body[key]` that are text; `None` without a list.
fn strings(body: &Object, key: &str) -> Option<Vec<String>> {
    let all = body.get(key)?.as_array()?;
    let texts = all.iter().filter_map(Value::as_str);
    Some(texts.map(str::to_owned).collect())
}

/// `POST /api/vault/env/<what>`, always on the current workspace.
pub(super) fn env(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    if !asked.post() {
        let error = "method not allowed";
        return Ok(fail(StatusCode::METHOD_NOT_ALLOWED, error));
    }
    let body = members(asked.body);
    let file = match word(&body, "file") {
        "" => DEFAULT_ENV_FILE,
        file => file,
    };
    let folder = group.workspace.current()?;
    let opened = group.opened()?;
    let files = &opened.files;
    let answer = |made: Result<Value, EnvFileError>| match made {
        Ok(data) => ok(data),
        Err(e) => bad(&cut(&e, 240)),
    };
    let is = |key: &str| body.get(key) == Some(&Value::Bool(true));
    Ok(match asked.path.rsplit('/').next() {
        Some("scan") => answer(files.scan(&folder, file).map(|s| json!(s))),
        Some("import") => {
            let options = EnvImportOptions {
                names: strings(&body, "names"),
                confirm_replace: strings(&body, "confirmReplace").unwrap_or_default(),
                blank: is("blank"),
                gitignore: is("gitignore"),
            };
            // Which entries it would replace is asked of the user, so none may come in between.
            let turn = group.in_turn();
            let imported = files.import(&folder, file, &options);
            drop(turn);
            if imported.as_ref().is_ok_and(|r| !r.imported.is_empty()) {
                group.agent.reload_credentials();
            }
            answer(imported.map(|r| json!(r)))
        }
        Some("materialize") => {
            let minutes = minutes(&body);
            answer(files.materialize(&folder, file, minutes).map(|m| json!(m)))
        }
        _ => answer(files.unmaterialize(&folder, file).map(|u| json!(u))),
    })
}

/// The destinations' routes.
pub(super) fn destinations(group: &SettingsGroup, asked: &Asked<'_>) -> Routed {
    let what = asked.path.trim_start_matches("/api/vault/");
    let wanted = if what == "destinations" {
        "GET"
    } else {
        "POST"
    };
    if asked.method != wanted {
        let error = "method not allowed";
        return Ok(fail(StatusCode::METHOD_NOT_ALLOWED, error));
    }
    let opened = group.opened()?;
    Ok(
        destination(group, &opened, what, &members(asked.body)).unwrap_or_else(|e| {
            let at = if e.status == 500 { 300 } else { 400 };
            let status = StatusCode::from_u16(e.status);
            let status = status.unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            fail(status, &cut(&e, at))
        }),
    )
}

fn destination(
    group: &SettingsGroup,
    opened: &Opened,
    what: &str,
    body: &Object,
) -> Result<Answer, DestinationError> {
    let all = &opened.destinations;
    let id = word(body, "id");
    // To forget one takes no connector.
    match what {
        "destinations" => return Ok(ok(all.view()?)),
        "destinations/remove" => return Ok(ok(json!({ "removed": all.remove(id)? }))),
        _ => {}
    }
    let addon = connector_status("kms");
    if !addon.installed {
        let error = format!("Enterprise add-on not installed: {}", addon.note);
        return Ok(fail(StatusCode::CONFLICT, &error));
    }
    let refs = strings(body, "refs");
    Ok(ok(match what {
        "destinations/save" => all.save(&Value::Object(body.clone()))?,
        "destinations/auto-backup" => {
            let on = body.get("on") == Some(&Value::Bool(true));
            match all.set_auto_backup(id, on)? {
                Some(changed) => changed,
                None => return Ok(fail(StatusCode::NOT_FOUND, "unknown destination")),
            }
        }
        "destinations/check" => json!(all.check(id)?),
        "destinations/list" => json!(all.list(id)?),
        "push" => json!(all.push(id, refs.as_deref())?),
        _ => {
            let pulled = all.pull(id, refs.as_deref())?;
            if pulled.added + pulled.updated > 0 {
                group.agent.reload_credentials();
            }
            json!(pulled)
        }
    }))
}

/// For how long a `.env` is filled; its bounds are the callee's.
fn minutes(body: &Object) -> u32 {
    let whole = body.get("minutes").and_then(Value::as_f64).map(f64::floor);
    // What is no `u32` is below or above the bounds.
    match whole {
        None => DEFAULT_MINUTES,
        Some(n) if n < 1.0 => 1,
        Some(n) => format!("{n}").parse().unwrap_or(u32::MAX),
    }
}
