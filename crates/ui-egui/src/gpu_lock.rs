//! One GPU test at a time.
//!
//! A harness that calls `render()` creates a wgpu device on first use and drops it with the
//! harness. Two of those at once in one process crash it on Windows (an access violation or
//! `STATUS_HEAP_CORRUPTION` inside the graphics driver, about every other run when two render
//! tests overlap; never when they run one after the other). Every test that renders holds this
//! lock from its first line, so the device lives and dies while no other test has one.

use std::sync::{Mutex, MutexGuard, PoisonError};

static GPU: Mutex<()> = Mutex::new(());

/// Take it as the first statement of the test (`let _gpu = gpu_lock();`), before the harness,
/// so it is released only after the harness and its device are dropped.
pub(crate) fn gpu_lock() -> MutexGuard<'static, ()> {
    // A render test that failed while holding it must not fail the others too.
    GPU.lock().unwrap_or_else(PoisonError::into_inner)
}

#[test]
fn every_test_that_renders_holds_the_gpu_lock() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut missing = Vec::new();
    let mut renders = 0;
    for entry in std::fs::read_dir(&src).expect("src") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|e| e != "rs") || path.ends_with("gpu_lock.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read");
        for (at, _) in text.match_indices(".render()") {
            renders += 1;
            // The test this call is in: from its `#[test]` to the call.
            let test = text[..at].rfind("#[test]").map_or("", |start| &text[start..at]);
            if !test.contains("let _gpu = gpu_lock();") && !test.contains("let _gpu = crate::gpu_lock::gpu_lock();") {
                let line = text[..at].lines().count();
                missing.push(format!("{}:{line}", path.file_name().unwrap_or_default().to_string_lossy()));
            }
        }
    }
    assert!(renders > 0, "the scan found no render call: did the harness API change?");
    assert!(missing.is_empty(), "render without the GPU lock (two at once crash the process): {missing:?}");
}
