//! Local token-usage analysis: reads the Claude Code and Codex session logs on demand and
//! aggregates them. Nothing here runs in the background; callers decide when to `scan`.

pub mod aggregate;
pub mod parse;
pub mod pricing;
pub mod record;
pub mod scan;

pub use aggregate::{Query, Report, build};
pub use record::{Counts, Record};
pub use scan::{Scan, Sources, default_cache_path, run as scan};
