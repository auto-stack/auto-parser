/* Sample Rust module exercising lifetimes, nested /* block comments */,
   traits, impls, enums, structs, and lightweight Tier A navigation. */
use std::collections::HashMap;
use std::fmt;

pub const DEFAULT_LIMIT: usize = 128;
pub const ENGINE_NAME: &str = "auto-parser-rust";

pub enum Status {
    Idle,
    Running,
    Failed,
}

pub trait Summarizer {
    fn summary(&self) -> String;
    fn score(&self) -> usize;
}

pub struct BorrowedView<'a> {
    pub label: &'a str,
    pub offset: usize,
    pub len: usize,
}

pub struct IndexStats {
    pub files: usize,
    pub symbols: usize,
    pub status: Status,
}

impl<'a> BorrowedView<'a> {
    pub fn new(label: &'a str, offset: usize, len: usize) -> Self {
        Self {
            label,
            offset,
            len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn slice_text(&self) -> &'a str {
        self.label
    }
}

impl Summarizer for IndexStats {
    fn summary(&self) -> String {
        ENGINE_NAME.to_string()
    }

    fn score(&self) -> usize {
        self.files + self.symbols
    }
}

pub fn new_stats(files: usize, symbols: usize) -> IndexStats {
    let status = if files > 0 {
        Status::Running
    } else {
        Status::Idle
    };
    IndexStats {
        files,
        symbols,
        status,
    }
}

pub fn clamp_limit(requested: usize) -> usize {
    if requested == 0 {
        return DEFAULT_LIMIT;
    }
    if requested > DEFAULT_LIMIT {
        return DEFAULT_LIMIT;
    }
    requested
}

pub fn sum_counts(values: &[usize]) -> usize {
    let mut total = 0;
    for v in values {
        total += v;
    }
    total
}

pub fn describe_status(status: Status) -> &'static str {
    match status {
        Status::Idle => "idle",
        Status::Running => "running",
        Status::Failed => "failed",
    }
}

pub mod helpers {
    pub fn compute_ratio(done: usize, total: usize) -> usize {
        if total == 0 {
            return 0;
        }
        (done * 100) / total
    }
}

pub fn run_check() -> usize {
    let view = BorrowedView::new("main.rs", 0, 7);
    if view.is_empty() {
        return 0;
    }
    let stats = new_stats(4, 32);
    let _label = describe_status(Status::Running);
    let lim = clamp_limit(64);
    helpers::compute_ratio(stats.score(), lim)
}
