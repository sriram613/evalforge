//! Grading: turns a finished exchange into one `Check` per rule.
//!
//! Two graders, kept separate on purpose: `judge` asks a model about
//! plain-English rules; `tools` decides tool-call rules exactly, in code.
//! Pass/fail is never decided by a model (see `judge` docs for why).

mod judge;
mod tools;

pub use judge::{Judge, attach_second, grade, transcript};
pub use tools::tool_checks;
