// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The in-memory job ledger and artifact store the render tests share.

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
