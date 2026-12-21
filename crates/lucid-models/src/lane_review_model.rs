// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewRowKind {
    Ctx,
    Add,
    Del,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRow {
    pub kind: ReviewRowKind,
    pub old: Option<u64>,
    pub new: Option<u64>,
    pub text: String,
}

/// What `Pick<ReviewRow, "old" | "new">` is in TS.
pub trait RowPosition {
    fn old(&self) -> Option<u64>;
    fn new(&self) -> Option<u64>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPos {
    pub old: Option<u64>,
    pub new: Option<u64>,
}

impl RowPosition for ReviewRow {
    fn old(&self) -> Option<u64> {
        self.old
    }
    fn new(&self) -> Option<u64> {
        self.new
    }
}

impl RowPosition for RowPos {
    fn old(&self) -> Option<u64> {
        self.old
    }
    fn new(&self) -> Option<u64> {
        self.new
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewHunk {
    pub header: String,
    pub rows: Vec<ReviewRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewFileStatus {
    Modified,
    Added,
    Deleted,
    Untracked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFile {
    pub path: String,
    pub status: ReviewFileStatus,
    pub hunks: Vec<ReviewHunk>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaneReviewView {
    pub base: String,
    pub base_label: String,
    pub files: Vec<ReviewFile>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneReviewResult {
    Ok { review: LaneReviewView },
    Err { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewNote {
    pub path: String,
    pub rows: Vec<ReviewRow>,
    pub text: String,
}

pub const NOTE_MAX_ROWS: usize = 60;
pub const QUOTE_LINE_MAX: usize = 400;
pub const FILE_MAX_ROWS: usize = 4000;

pub fn unquote_git_path(s: &str) -> String {
    todo!()
}

/// `max_rows`: pass FILE_MAX_ROWS for the TS default.
pub fn parse_unified_diff(text: &str, max_rows: usize) -> Vec<ReviewFile> {
    todo!()
}

/// `max_rows`: pass FILE_MAX_ROWS for the TS default.
pub fn added_file_diff(path: &str, text: &str, max_rows: usize) -> ReviewFile {
    todo!()
}

/// Inclusive row range; `to` is -1 (with from 0) for an empty hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HunkSelection {
    pub from: i64,
    pub to: i64,
}

/// `beyond`: -1, 0 or 1. anchor/focus/max_rows are JS numbers (NaN and +-Infinity allowed). Pass NOTE_MAX_ROWS as f64 for the TS default.
pub fn select_in_hunk(len: usize, anchor: f64, focus: f64, beyond: i8, max_rows: f64) -> HunkSelection {
    todo!()
}

pub fn range_label<R: RowPosition>(rows: &[R]) -> String {
    todo!()
}

pub fn note_location<R: RowPosition>(path: &str, rows: &[R]) -> String {
    todo!()
}

/// f64::INFINITY when no row has a line number.
pub fn first_line<R: RowPosition>(rows: &[R]) -> f64 {
    todo!()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowsLocation {
    pub file: usize,
    pub hunk: usize,
    pub from: usize,
    pub to: usize,
}

pub fn find_rows(files: &[ReviewFile], path: &str, rows: &[ReviewRow]) -> Option<RowsLocation> {
    todo!()
}

pub fn quote_row(r: &ReviewRow) -> String {
    todo!()
}
