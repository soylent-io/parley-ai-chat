//! Typst for PDF export and formulas: a closed [`World`](typst::World), fonts,
//! and LaTeX formulas turned into checked Typst math. No UI, no network.

pub mod fonts;
mod latex;
pub mod math;
pub mod world;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;

/// Deeply nested input recurses in the parsers and in the layout.
pub const STACK_SIZE: usize = 64 * 1024 * 1024;

/// Frees what Typst remembers of earlier documents.
fn forget() {
    typst::comemo::evict(0);
}

/// The same, but not what was used since the last time.
fn forget_unused() {
    typst::comemo::evict(1);
}

/// Runs a job that converts formulas or compiles, on a thread with enough stack,
/// and frees what Typst remembers of it. `None` if it panicked.
pub fn run<T: Send>(job: impl FnOnce() -> T + Send) -> Option<T> {
    let job = || {
        let result = catch_unwind(AssertUnwindSafe(job));
        forget();
        result.ok()
    };
    thread::scope(|scope| {
        let thread = thread::Builder::new()
            .name("typst".into())
            .stack_size(STACK_SIZE)
            .spawn_scoped(scope, job);
        thread.ok()?.join().ok()?
    })
}
