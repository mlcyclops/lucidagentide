// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The lists hold one file's text at a time. A file of its own: the counting allocator sees the
//! whole test binary.

use lucid_jobs::goal_memory::GoalStore;
use lucid_jobs::report_store::Shelf;
use std::alloc::{GlobalAlloc, Layout, System};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

static LIVE: AtomicUsize = AtomicUsize::new(0);
static HIGH: AtomicUsize = AtomicUsize::new(0);

struct Counting;

// SAFETY: every call goes to `System` unchanged; the counters never touch the memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds the contract of `alloc`.
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
            HIGH.fetch_max(live, Relaxed);
        }
        block
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller passes a block of this allocator, which is a block of `System`.
        unsafe { System.dealloc(block, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The most bytes `run` held beyond what was live when it started.
fn peak_of(run: impl FnOnce()) -> usize {
    let before = LIVE.load(Relaxed);
    HIGH.store(before, Relaxed);
    run();
    HIGH.load(Relaxed).saturating_sub(before)
}

#[test]
fn char_goal_memory_lists_hold_one_file_at_a_time() {
    const FILE: usize = 2 * 1024 * 1024;
    let ws = std::env::temp_dir().join(format!("lucid-jobs-peak-{}", std::process::id()));
    let loops = ws.join(".omp").join("loops");
    fs::create_dir_all(&loops).expect("loops");
    let memory = format!("# Goal loop: g\n\n- condition: c\n{}", "x".repeat(FILE));
    let report = format!("# After-Action Report: g\n{}", "x".repeat(FILE));
    for i in 0..8 {
        fs::write(loops.join(format!("{i}-g.md")), &memory).expect("memory");
        fs::write(loops.join(format!("{i}-g.report.md")), &report).expect("report");
    }
    let store = GoalStore::new(&ws);
    let resumable = peak_of(|| assert_eq!(store.list_resumable().len(), 8));
    let reports = peak_of(|| assert_eq!(store.list_reports(50, Shelf::Active).len(), 8));
    let _ = fs::remove_dir_all(&ws);
    // One file costs up to three times its size while its buffer grows; all of them, eight or more.
    assert!(resumable < 6 * FILE, "list_resumable held {resumable}");
    assert!(reports < 6 * FILE, "list_reports held {reports}");
}
