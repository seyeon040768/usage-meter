//! Usage sources. CONTRACT (orchestrator): the trait and `all()` signature are fixed;
//! the `providers` agent implements claude.rs / codex.rs / agy.rs.
//!
//! Rules: blocking I/O only (called from a background thread), short timeouts (≤15s),
//! never log or return secrets, never write to other apps' credential stores.

use crate::config::Config;
use crate::model::{ServiceId, UsageSnapshot};

pub mod agy;
pub mod claude;
pub mod claude_statusline;
pub mod codex;
mod credman;
mod hidden;
mod http;
#[cfg(test)]
mod smoke;

pub trait Provider: Send + Sync {
    fn id(&self) -> ServiceId;
    /// Fetches current usage. Errors become `FetchStatus::Error`/`Stale` in the snapshot,
    /// so this never panics and always returns a snapshot for `self.id()`.
    fn fetch(&self, config: &Config) -> UsageSnapshot;
}

pub fn all() -> Vec<Box<dyn Provider>> {
    vec![
        Box::new(claude::ClaudeProvider::default()),
        Box::new(codex::CodexProvider::default()),
        Box::new(agy::AgyProvider::default()),
    ]
}
