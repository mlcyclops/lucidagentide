//! Google Drive `drive.file` helpers for the relay-codes file, over the injected [`Fetch`] seam.

use crate::support::{Fetch, HttpRequest, HttpResponse, encode_uri_component, random_base36};
use serde_json::{Value, json};
use std::fmt;

pub const DRIVE_FILE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// Display text equals the TS `Error.message`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveError(pub String);

impl fmt::Display for DriveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DriveError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareRole {
    Reader,
    Writer,
}

fn auth_headers(token: &str, extra: Option<(&str, String)>) -> Vec<(String, String)> {
    let mut h = vec![("authorization".to_string(), format!("Bearer {token}"))];
    if let Some((k, v)) = extra {
        h.push((k.to_string(), v));
    }
    h
}

fn send(f: &dyn Fetch, req: &HttpRequest) -> Result<HttpResponse, DriveError> {
    f.fetch(req).map_err(DriveError)
}

fn first_file_id(resp: &HttpResponse) -> Option<String> {
    let body: Value = serde_json::from_str(&resp.body).ok()?;
    let id = body
        .as_object()?
        .get("files")?
        .as_array()?
        .first()?
        .as_object()?
        .get("id")?;
    id.as_str().map(str::to_string)
}

pub fn find_relay_file(
    token: &str,
    name: &str,
    f: &dyn Fetch,
) -> Result<Option<String>, DriveError> {
    let q = encode_uri_component(&format!("name='{name}' and trashed=false"));
    let url = format!(
        "https://www.googleapis.com/drive/v3/files?q={q}&spaces=drive&fields=files(id,name)&pageSize=5"
    );
    let req = HttpRequest {
        headers: auth_headers(token, None),
        ..HttpRequest::get(&url)
    };
    let resp = send(f, &req)?;
    if !resp.ok() {
        return Err(DriveError(format!("drive list failed ({})", resp.status)));
    }
    Ok(first_file_id(&resp))
}

pub fn create_relay_file(
    token: &str,
    name: &str,
    content: &str,
    f: &dyn Fetch,
) -> Result<String, DriveError> {
    let boundary = format!("lucidrelay{}", random_base36(11));
    let metadata = json!({ "name": name, "mimeType": "application/json" }).to_string();
    let body = format!(
        "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: application/json\r\n\r\n{content}\r\n--{boundary}--"
    );
    let req = HttpRequest {
        method: "POST".into(),
        url: "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart&fields=id"
            .into(),
        headers: auth_headers(
            token,
            Some((
                "content-type",
                format!("multipart/related; boundary={boundary}"),
            )),
        ),
        body: Some(body),
        timeout_ms: None,
    };
    let resp = send(f, &req)?;
    if !resp.ok() {
        return Err(DriveError(format!("drive create failed ({})", resp.status)));
    }
    serde_json::from_str::<Value>(&resp.body)
        .ok()
        .and_then(|j| j.get("id").and_then(Value::as_str).map(str::to_string))
        .ok_or_else(|| DriveError("drive create: response had no file id".into()))
}

pub fn read_relay_file(token: &str, file_id: &str, f: &dyn Fetch) -> Result<String, DriveError> {
    let url = format!(
        "https://www.googleapis.com/drive/v3/files/{}?alt=media",
        encode_uri_component(file_id)
    );
    let req = HttpRequest {
        headers: auth_headers(token, None),
        ..HttpRequest::get(&url)
    };
    let resp = send(f, &req)?;
    if !resp.ok() {
        return Err(DriveError(format!("drive read failed ({})", resp.status)));
    }
    Ok(resp.body)
}

pub fn update_relay_file(
    token: &str,
    file_id: &str,
    content: &str,
    f: &dyn Fetch,
) -> Result<(), DriveError> {
    let req = HttpRequest {
        method: "PATCH".into(),
        url: format!(
            "https://www.googleapis.com/upload/drive/v3/files/{}?uploadType=media&fields=id",
            encode_uri_component(file_id)
        ),
        headers: auth_headers(token, Some(("content-type", "application/json".into()))),
        body: Some(content.to_string()),
        timeout_ms: None,
    };
    let resp = send(f, &req)?;
    if !resp.ok() {
        return Err(DriveError(format!("drive update failed ({})", resp.status)));
    }
    Ok(())
}

pub fn share_relay_file(
    token: &str,
    file_id: &str,
    email: &str,
    f: &dyn Fetch,
    role: ShareRole,
) -> Result<(), DriveError> {
    let role = match role {
        ShareRole::Reader => "reader",
        ShareRole::Writer => "writer",
    };
    let req = HttpRequest {
        method: "POST".into(),
        url: format!(
            "https://www.googleapis.com/drive/v3/files/{}/permissions?fields=id",
            encode_uri_component(file_id)
        ),
        headers: auth_headers(token, Some(("content-type", "application/json".into()))),
        body: Some(json!({ "type": "user", "role": role, "emailAddress": email }).to_string()),
        timeout_ms: None,
    };
    let resp = send(f, &req)?;
    if !resp.ok() {
        return Err(DriveError(format!("drive share failed ({})", resp.status)));
    }
    Ok(())
}

pub fn ensure_relay_file(
    token: &str,
    name: &str,
    initial_content: &str,
    f: &dyn Fetch,
) -> Result<String, DriveError> {
    match find_relay_file(token, name, f)? {
        Some(id) => Ok(id),
        None => create_relay_file(token, name, initial_content, f),
    }
}
