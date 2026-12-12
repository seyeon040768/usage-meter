//! One deduplicated usage event read from a session log.

use serde::{Deserialize, Serialize};
use usage_meter_core::model::{ServiceId, UnixSecs};

use crate::classify::Intent;

/// Project name used when a log does not say which directory the session ran in.
pub const UNKNOWN_PROJECT: &str = "(알 수 없음)";

/// Longest command or path kept from a tool call. Longer text is cut, never stored whole.
pub const MAX_DETAIL_CHARS: usize = 80;

/// Token counts. `input` excludes cache reads so the four fields do not overlap.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

impl Counts {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_write
    }

    pub fn is_zero(&self) -> bool {
        self.total() == 0
    }

    pub fn add(&mut self, other: &Counts) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
    }
}

/// One tool call made in a turn. Only a short summary is kept: no tool input or output text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolUse {
    /// Provider call id. Streamed chunks of one response may repeat it, so it is used to merge.
    pub id: String,
    pub name: String,
    /// Command, file path or pattern, cut to `MAX_DETAIL_CHARS`. Empty when none applies.
    pub detail: String,
    /// The tool reported an error for this call.
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub service: ServiceId,
    /// Identifies the API call; repeated log lines for one call share it.
    pub key: String,
    pub ts: UnixSecs,
    pub model: String,
    pub project: String,
    pub session: String,
    pub counts: Counts,
    /// Index of the user prompt this call belongs to within its session; 0 = before any prompt.
    pub turn: u32,
    /// What the turn's user prompt asked for, from its keywords. The prompt text is not stored.
    pub intent: Intent,
    pub tools: Vec<ToolUse>,
}

/// Keeps one record per `(service, key)`. When a call was logged several times (streaming
/// chunks, resumed sessions), the copy with the most output tokens is the final one.
pub fn dedupe<'a>(records: impl IntoIterator<Item = &'a Record>) -> Vec<&'a Record> {
    use std::collections::HashMap;
    let mut best: HashMap<(ServiceId, &str), &Record> = HashMap::new();
    for record in records {
        best.entry((record.service, record.key.as_str()))
            .and_modify(|kept| {
                if record.counts.output >= kept.counts.output {
                    *kept = record;
                }
            })
            .or_insert(record);
    }
    best.into_values().collect()
}

/// Cuts a string to `MAX_DETAIL_CHARS` characters on a character boundary.
pub fn detail_text(text: &str) -> String {
    let trimmed = text.trim();
    trimmed.chars().take(MAX_DETAIL_CHARS).collect()
}
