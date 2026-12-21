//! Scripted resolver and transport shared by the fetch tests.
#![allow(dead_code)]

use lucid_skills::kgw_url_fetch::{Request, Resolver, Response, Transport};
use std::cell::RefCell;
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub url: String,
    pub host: String,
}

type Answer = Box<dyn Fn(&str, usize, &Request) -> Result<Response, String>>;

/// Records where each request went and answers with `answer(url, call index, request)`.
pub struct Fetcher {
    pub calls: RefCell<Vec<Call>>,
    answer: Answer,
}

pub fn fetcher(
    answer: impl Fn(&str, usize, &Request) -> Result<Response, String> + 'static,
) -> Fetcher {
    Fetcher {
        calls: RefCell::new(Vec::new()),
        answer: Box::new(answer),
    }
}

impl Fetcher {
    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }
}

pub fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

impl Transport for Fetcher {
    fn get(&self, url: &str, req: &Request) -> Result<Response, String> {
        let n = self.calls.borrow().len();
        self.calls.borrow_mut().push(Call {
            url: url.to_string(),
            host: header(req, "host").unwrap_or("").to_string(),
        });
        (self.answer)(url, n, req)
    }
}

pub struct Dns {
    pub asked: RefCell<Vec<String>>,
    map: HashMap<String, Vec<String>>,
}

pub fn dns(entries: &[(&str, &[&str])]) -> Dns {
    Dns {
        asked: RefCell::new(Vec::new()),
        map: entries
            .iter()
            .map(|(h, a)| (h.to_string(), a.iter().map(|s| s.to_string()).collect()))
            .collect(),
    }
}

pub fn public() -> Dns {
    dns(&[("example.com", &["93.184.216.34"])])
}

impl Resolver for Dns {
    fn resolve(&self, host: &str) -> Result<Vec<String>, String> {
        self.asked.borrow_mut().push(host.to_string());
        Ok(self.map.get(host).cloned().unwrap_or_default())
    }
}

pub fn resp(status: u16, headers: &[(&str, &str)], chunks: Vec<Vec<u8>>) -> Response {
    Response {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        body: Box::new(chunks.into_iter()),
    }
}

/// A 200 with one body chunk; `content_type` is sent as given.
pub fn html(body: &str, content_type: &str) -> Response {
    resp(
        200,
        &[("content-type", content_type)],
        vec![body.as_bytes().to_vec()],
    )
}

pub fn html_utf8(body: &str) -> Response {
    html(body, "text/html; charset=utf-8")
}

pub fn redirect(status: u16, location: &str) -> Response {
    resp(status, &[("location", location)], vec![])
}
