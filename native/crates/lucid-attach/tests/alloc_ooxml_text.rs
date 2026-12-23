// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! What one file may cost in memory, measured. Its own binary with one test: the counter is process-wide.

#[path = "support/zip.rs"]
#[expect(dead_code, reason = "this test uses only `pkg`")]
mod zip_support;

use lucid_attach::ooxml_text::{OOXML_LIMITS, OoxmlFormat, extract_ooxml_text};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use zip_support::pkg;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

// SAFETY: every call goes to `System` unchanged; the counters do not touch the memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(live, Relaxed);
        // SAFETY: the caller upholds `alloc`'s contract, passed through as it is.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        // SAFETY: `ptr` came from `System.alloc` above with this layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A part name may be 64 KB and `workbook.xml` may list it millions of times. Copying the name per listing
/// lets a 262 KB file exhaust memory, and a failed allocation aborts the process.
#[test]
fn alloc_ooxml_text_a_long_part_name_listed_many_times_is_not_copied_per_listing() {
    let part = format!("worksheets/{}.xml", "n".repeat(60_000));
    let rels = format!(r#"<Relationships><Relationship Id="a" Target="{part}"/></Relationships>"#);
    let listed = format!(
        "<workbook>{}</workbook>",
        r#"<sheet r:id="a"/>"#.repeat(2_000)
    );
    let data = pkg(&[
        ("xl/workbook.xml", &listed),
        ("xl/_rels/workbook.xml.rels", &rels),
        (&format!("xl/{part}"), "<a/>"),
    ]);
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let out = extract_ooxml_text(OoxmlFormat::Xlsx, &data, &OOXML_LIMITS).expect("xlsx");
    let peak = PEAK.load(Relaxed) - before;
    assert_eq!(out.parts, 2_000);
    // 2,000 copies of the name would be 120 MB.
    assert!(peak < 20_000_000, "peak allocation {peak} bytes");
}
