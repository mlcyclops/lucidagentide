// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Red-state skeleton: signatures only. Port of the PURE policy of desktop/git_broker.ts.
// Paths are Windows strings with node `path.win32` semantics on any host (hand-written, see PORTING.md).
// Not ported: hold/Held (Win32 FFI), runBrokeredGit/run/serialize/emptyHooksDir/realish (process spawn, Bun runtime).
#![allow(unused_variables)]

use serde::Serialize;
use std::collections::BTreeMap;

/// Keys of the TS SUBCOMMANDS table, in table order.
pub const BROKERED_SUBCOMMANDS: &[&str] = &[
    "add",
    "apply",
    "blame",
    "branch",
    "cat-file",
    "checkout",
    "cherry",
    "cherry-pick",
    "clean",
    "clone",
    "commit",
    "config",
    "count-objects",
    "describe",
    "diff",
    "diff-tree",
    "fetch",
    "for-each-ref",
    "format-patch",
    "fsck",
    "gc",
    "grep",
    "init",
    "log",
    "ls-files",
    "ls-remote",
    "ls-tree",
    "merge",
    "merge-base",
    "mv",
    "name-rev",
    "pull",
    "push",
    "range-diff",
    "rebase",
    "reflog",
    "remote",
    "reset",
    "restore",
    "rev-list",
    "rev-parse",
    "revert",
    "rm",
    "shortlog",
    "show",
    "show-branch",
    "show-ref",
    "stash",
    "status",
    "switch",
    "symbolic-ref",
    "tag",
    "update-index",
    "version",
    "whatchanged",
];

/// The first config key not on the allowlist (case-insensitive patterns), or None.
pub fn refused_config_key<'a>(keys: &[&'a str]) -> Option<&'a str> {
    unimplemented!()
}

/// Where a path-like argument lands (win32 resolve), or None when it is not path-like.
pub fn arg_path(value: &str, cwd: &str) -> Option<String> {
    unimplemented!()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubRepo {
    Required,
    Optional,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PushUpstream {
    pub remote: String,
    pub refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Track {
    pub branch: Option<String>,
    pub start: Option<String>,
    pub explicit: bool,
    pub none: bool,
    pub guess: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitPlan {
    pub sub: String,
    pub args: Vec<String>,
    pub repo: SubRepo,
    pub network: bool,
    pub held: bool,
    pub push_upstream: Option<PushUpstream>,
    pub track: Option<Track>,
    pub paths: Vec<String>,
}

/// Ok(plan) or Err(the refusal text the agent reads).
pub fn plan_git_call(argv: &[&str], cwd: &str, workspace: &str) -> Result<GitPlan, String> {
    unimplemented!()
}

/// `-c k=v` pairs (flattened) then "--no-pager".
pub fn forced_config(hooks_dir: &str, proxy_url: Option<&str>) -> Vec<String> {
    unimplemented!()
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BrokerEnvOpts<'a> {
    pub git_dir: Option<&'a str>,
    pub common_dir: Option<&'a str>,
    pub work_tree: Option<&'a str>,
    pub proxy_url: Option<&'a str>,
}

/// `base` entries with an undefined value in TS are simply absent here.
pub fn broker_env(base: &BTreeMap<String, String>, o: BrokerEnvOpts) -> BTreeMap<String, String> {
    unimplemented!()
}

pub fn push_upstream_calls(up: &PushUpstream, current: Option<&str>) -> Vec<Vec<String>> {
    unimplemented!()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineWorktree {
    pub top: String,
    pub git_dir: String,
    pub common_dir: String,
}

pub fn worktree_record(root: &str, top: &str) -> EngineWorktree {
    unimplemented!()
}

/// `v` is the JSON of a record read back from disk ({top, gitDir, commonDir}).
pub fn is_engine_worktree(v: &serde_json::Value) -> bool {
    unimplemented!()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundRepo {
    pub top: String,
    pub git_dir: String,
    pub common_dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PathKind {
    Dir,
    File,
    Reparse,
}

/// What find_repo may ask of the disk. `read` defaults to "unreadable".
pub trait RepoIo {
    fn kind(&self, p: &str) -> Option<PathKind>;
    fn read(&self, p: &str) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum FindRepo {
    Found(FoundRepo),
    Refuse(String),
    NotFound,
}

pub fn find_repo(
    cwd: &str,
    workspace: &str,
    io: &dyn RepoIo,
    worktree: Option<&EngineWorktree>,
) -> FindRepo {
    unimplemented!()
}

#[derive(Debug, Clone, PartialEq)]
pub struct LaneGitScope {
    pub folder: String,
    pub worktree: Option<EngineWorktree>,
}

#[derive(Debug, Clone, Copy)]
pub struct BrokerCall<'a> {
    pub lane_id: Option<&'a str>,
    pub target: &'a str,
    pub cwd: &'a str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrokerScope {
    pub workspace: String,
    pub worktree: Option<EngineWorktree>,
}

/// Ok(scope) or Err(reason).
pub fn broker_scope(
    call: BrokerCall,
    lane_scope: &dyn Fn(&str) -> Option<LaneGitScope>,
    main_workspace: &str,
) -> Result<BrokerScope, String> {
    unimplemented!()
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrokerResult {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: String,
    pub refused: Option<String>,
    pub sub: String,
}

pub fn refused_git_call(args: &[&str], why: &str) -> BrokerResult {
    unimplemented!()
}
