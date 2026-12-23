// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The in-memory job ledger, artifact store and HTTP fake the tests share.

#![allow(
    dead_code,
    clippy::allow_attributes,
    reason = "each test binary uses its own part"
)]

use std::collections::BTreeMap;
use std::io;

use lucid_media::creator_image::{ArtifactIo, CreatorArtifact, artifact_ledger, fold_artifacts};
use lucid_media::creator_jobs::{
    CreateJobInput, CreatorJob, CreatorJobKind, JobIo, create_job, fold_jobs, jobs_ledger,
    start_job,
};

pub(crate) const BASE: &str = "/base";

#[derive(Default)]
pub(crate) struct Jobs {
    pub(crate) files: BTreeMap<String, String>,
    ids: u32,
}

impl JobIo for Jobs {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn read_text(&mut self, path: &str) -> String {
        self.files.get(path).cloned().unwrap_or_default()
    }
    fn append_line(&mut self, path: &str, line: &str) {
        let file = self.files.entry(path.to_string()).or_default();
        file.push_str(line);
        file.push('\n');
    }
    fn now(&mut self) -> i64 {
        1000 + i64::from(self.ids)
    }
    fn id(&mut self) -> String {
        self.ids += 1;
        format!("job_{}", self.ids)
    }
}

impl Jobs {
    /// A job that is already running, as the engine hands one to a runner.
    pub(crate) fn started(&mut self, label: &str, provider: &str) -> String {
        let input = CreateJobInput {
            kind: CreatorJobKind::Render,
            label: label.to_string(),
            provider: Some(provider.to_string()),
            admission: None,
        };
        let job = create_job(self, BASE, &input);
        assert!(start_job(self, BASE, &job.id, None), "the job starts");
        job.id
    }

    pub(crate) fn job(&self, id: &str) -> CreatorJob {
        let ledger = self.files.get(&jobs_ledger(BASE)).expect("a ledger");
        fold_jobs(ledger)
            .into_iter()
            .find(|j| j.id == id)
            .expect("the job")
    }
}

#[derive(Default)]
pub(crate) struct Artifacts {
    pub(crate) texts: BTreeMap<String, String>,
    pub(crate) bytes: BTreeMap<String, Vec<u8>>,
    ids: u32,
}

impl ArtifactIo for Artifacts {
    fn ensure_dir(&mut self, _dir: &str) {}
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> io::Result<()> {
        self.bytes.insert(path.to_string(), bytes.to_vec());
        Ok(())
    }
    fn write_text(&mut self, path: &str, text: &str) -> io::Result<()> {
        self.texts.insert(path.to_string(), text.to_string());
        Ok(())
    }
    fn append_line(&mut self, path: &str, line: &str) -> io::Result<()> {
        let file = self.texts.entry(path.to_string()).or_default();
        file.push_str(line);
        file.push('\n');
        Ok(())
    }
    fn read_text(&mut self, path: &str) -> String {
        self.texts.get(path).cloned().unwrap_or_default()
    }
    fn now(&mut self) -> i64 {
        2000
    }
    fn id(&mut self) -> String {
        self.ids += 1;
        format!("art_{}", self.ids)
    }
}

impl Artifacts {
    pub(crate) fn stored(&self) -> Vec<CreatorArtifact> {
        self.texts
            .get(&artifact_ledger(BASE))
            .map_or_else(Vec::new, |l| fold_artifacts(l))
    }
}

pub(crate) mod http {
    //! A scripted [`ComfyTransport`] that records what was sent.

    use std::collections::VecDeque;
    use std::io;

    use lucid_media::creator_image::{
        ComfyBody, ComfyMethod, ComfyRequest, ComfyResponse, ComfyTransport,
    };
    use serde_json::Value;

    /// A form field as sent: name, (file name, media type), bytes.
    pub(crate) type Field = (String, Option<(String, String)>, Vec<u8>);

    pub(crate) struct Sent {
        pub(crate) method: ComfyMethod,
        pub(crate) url: String,
        pub(crate) headers: Vec<(String, String)>,
        pub(crate) body: String,
        pub(crate) form: Vec<Field>,
        pub(crate) timeout_ms: u64,
    }

    impl Sent {
        pub(crate) fn header(&self, name: &str) -> Option<&str> {
            self.headers
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        }

        pub(crate) fn json(&self) -> Value {
            serde_json::from_str(&self.body).expect("a JSON body")
        }
    }

    /// Answers from a queue. An empty queue is a dead server.
    #[derive(Default)]
    pub(crate) struct Http {
        pub(crate) replies: VecDeque<io::Result<ComfyResponse>>,
        pub(crate) seen: Vec<Sent>,
    }

    impl Http {
        pub(crate) fn new(replies: impl IntoIterator<Item = io::Result<ComfyResponse>>) -> Self {
            Self {
                replies: replies.into_iter().collect(),
                seen: Vec::new(),
            }
        }
    }

    impl ComfyTransport for Http {
        fn send(&mut self, request: &ComfyRequest<'_>) -> io::Result<ComfyResponse> {
            self.seen.push(Sent {
                method: request.method,
                url: request.url.to_string(),
                headers: request.headers.clone(),
                body: match request.body {
                    ComfyBody::Json(json) => json.to_string(),
                    _ => String::new(),
                },
                form: match request.body {
                    ComfyBody::Form(parts) => parts
                        .iter()
                        .map(|p| {
                            let file = p.file.map(|(n, m)| (n.to_string(), m.to_string()));
                            (p.name.to_string(), file, p.bytes.to_vec())
                        })
                        .collect(),
                    _ => Vec::new(),
                },
                timeout_ms: request.timeout_ms,
            });
            self.replies
                .pop_front()
                .unwrap_or_else(|| Err(io::ErrorKind::ConnectionRefused.into()))
        }
    }

    /// A reply, as the transport answers it.
    #[expect(clippy::unnecessary_wraps, reason = "what `send` returns")]
    pub(crate) fn raw(status: u16, body: &[u8]) -> io::Result<ComfyResponse> {
        Ok(ComfyResponse {
            status,
            content_type: Some("application/json".to_string()),
            content_disposition: None,
            body: body.to_vec(),
        })
    }

    pub(crate) fn reply(status: u16, body: &Value) -> io::Result<ComfyResponse> {
        raw(status, body.to_string().as_bytes())
    }
}
