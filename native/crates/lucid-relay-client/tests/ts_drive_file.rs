//! Port of `desktop/collab/drive_file.test.ts`: the Drive REST client over a mock fetch.
use lucid_relay_client::drive_file::{
    ShareRole, create_relay_file, ensure_relay_file, find_relay_file, read_relay_file,
    share_relay_file, update_relay_file,
};
use lucid_relay_client::support::{Fetch, HttpRequest, HttpResponse};
use std::cell::RefCell;

struct Mock<F: Fn(&HttpRequest) -> HttpResponse> {
    handler: F,
    calls: RefCell<Vec<HttpRequest>>,
}

impl<F: Fn(&HttpRequest) -> HttpResponse> Fetch for Mock<F> {
    fn fetch(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        self.calls.borrow_mut().push(req.clone());
        Ok((self.handler)(req))
    }
}

fn mock<F: Fn(&HttpRequest) -> HttpResponse>(handler: F) -> Mock<F> {
    Mock {
        handler,
        calls: RefCell::new(vec![]),
    }
}

fn resp(body: &str, status: u16) -> HttpResponse {
    HttpResponse {
        status,
        headers: vec![],
        body: body.to_string(),
    }
}

fn hdr<'a>(r: &'a HttpRequest, k: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(n, _)| n == k)
        .map(|(_, v)| v.as_str())
}

#[test]
fn ts_drive_file_queries_by_name_with_a_bearer_token_and_returns_the_first_id() {
    let m = mock(|_| {
        resp(
            r#"{"files":[{"id":"file123","name":"lucid_relay_codes"}]}"#,
            200,
        )
    });
    let id = find_relay_file("tok", "lucid_relay_codes", &m).unwrap();
    assert_eq!(id.as_deref(), Some("file123"));
    let calls = m.calls.borrow();
    assert!(calls[0].url.contains("/drive/v3/files?q="));
    // encodeURIComponent("name='lucid_relay_codes'")
    assert!(calls[0].url.contains("name%3D'lucid_relay_codes'"));
    assert_eq!(hdr(&calls[0], "authorization"), Some("Bearer tok"));
}

#[test]
fn ts_drive_file_returns_null_when_no_file_matches() {
    let m = mock(|_| resp(r#"{"files":[]}"#, 200));
    assert_eq!(
        find_relay_file("tok", "lucid_relay_codes", &m).unwrap(),
        None
    );
}

#[test]
fn ts_drive_file_throws_fail_closed_on_a_non_2xx() {
    let m = mock(|_| resp("nope", 403));
    let err = find_relay_file("tok", "x", &m).unwrap_err();
    assert!(err.to_string().contains("403"), "{err}");
}

#[test]
fn ts_drive_file_posts_a_multipart_upload_and_returns_the_new_id() {
    let m = mock(|_| resp(r#"{"id":"new1"}"#, 200));
    let id = create_relay_file("tok", "lucid_relay_codes", r#"{"v":1}"#, &m).unwrap();
    assert_eq!(id, "new1");
    let calls = m.calls.borrow();
    let c = &calls[0];
    assert!(
        c.url
            .contains("/upload/drive/v3/files?uploadType=multipart")
    );
    assert_eq!(c.method, "POST");
    assert!(
        hdr(c, "content-type")
            .unwrap()
            .contains("multipart/related; boundary=")
    );
    let body = c.body.as_deref().unwrap();
    assert!(body.contains(r#""name":"lucid_relay_codes""#));
    assert!(body.contains(r#"{"v":1}"#));
}

#[test]
fn ts_drive_file_readrelayfile_gets_alt_media_and_returns_the_body_text() {
    let m = mock(|_| resp("FILEBODY", 200));
    assert_eq!(read_relay_file("tok", "f1", &m).unwrap(), "FILEBODY");
    assert!(
        m.calls.borrow()[0]
            .url
            .contains("/drive/v3/files/f1?alt=media")
    );
}

#[test]
fn ts_drive_file_updaterelayfile_patches_uploadtype_media_with_the_content() {
    let m = mock(|_| resp("{}", 200));
    update_relay_file("tok", "f1", r#"{"v":1,"enc":"pin"}"#, &m).unwrap();
    let calls = m.calls.borrow();
    let c = &calls[0];
    assert_eq!(c.method, "PATCH");
    assert!(c.url.contains("/upload/drive/v3/files/f1?uploadType=media"));
    assert!(c.body.as_deref().unwrap().contains(r#""enc":"pin""#));
}

#[test]
fn ts_drive_file_sharerelayfile_posts_a_per_file_user_permission_writer_by_default() {
    let m = mock(|_| resp(r#"{"id":"perm1"}"#, 200));
    // The TS default role is "writer"; Rust has no default argument, so Writer is passed explicitly.
    share_relay_file("tok", "f1", "dana@team.io", &m, ShareRole::Writer).unwrap();
    let calls = m.calls.borrow();
    let c = &calls[0];
    assert!(c.url.contains("/drive/v3/files/f1/permissions"));
    let body: serde_json::Value = serde_json::from_str(c.body.as_deref().unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({"type": "user", "role": "writer", "emailAddress": "dana@team.io"})
    );
}

#[test]
fn ts_drive_file_fails_closed_when_a_share_is_refused() {
    let m = mock(|_| resp("no", 400));
    let err = share_relay_file("tok", "f1", "x@y.com", &m, ShareRole::Writer).unwrap_err();
    assert!(err.to_string().contains("400"), "{err}");
}

#[test]
fn ts_drive_file_reuses_an_existing_file_no_create() {
    let m = mock(|c| {
        if c.url.contains("?q=") {
            resp(r#"{"files":[{"id":"exists"}]}"#, 200)
        } else {
            resp("", 500)
        }
    });
    assert_eq!(
        ensure_relay_file("tok", "lucid_relay_codes", "{}", &m).unwrap(),
        "exists"
    );
    assert_eq!(m.calls.borrow().len(), 1); // only the list, no create
}

#[test]
fn ts_drive_file_creates_when_absent() {
    let m = mock(|c| {
        if c.url.contains("?q=") {
            resp(r#"{"files":[]}"#, 200)
        } else {
            resp(r#"{"id":"made"}"#, 200)
        }
    });
    assert_eq!(
        ensure_relay_file("tok", "lucid_relay_codes", "{}", &m).unwrap(),
        "made"
    );
    assert_eq!(m.calls.borrow().len(), 2); // list + create
}
