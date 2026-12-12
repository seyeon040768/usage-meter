//! Turns the text of one session log into usage records.
//!
//! Lines are pre-filtered by substring before JSON parsing: the Codex logs are hundreds of
//! megabytes and most lines carry no usage data.

use serde_json::Value;
use usage_meter_core::model::{ServiceId, parse_rfc3339};

use crate::record::{Counts, Record, UNKNOWN_PROJECT};

#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub records: Vec<Record>,
    /// Lines that contained usage markers but were not valid JSON or had an unexpected shape.
    pub skipped: u32,
}

/// Claude Code transcript (`~/.claude/projects/**/*.jsonl`).
///
/// Usage sits on `assistant` lines as `message.usage`. A streamed response is logged once per
/// chunk with the same `message.id`; `dedupe` later keeps the final one.
pub fn parse_claude(content: &str) -> Parsed {
    let mut out = Parsed::default();
    for line in content.lines() {
        if !line.contains("\"usage\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            out.skipped += 1;
            continue;
        };
        if value["type"] != "assistant" {
            continue;
        }
        let message = &value["message"];
        let usage = &message["usage"];
        let (Some(ts), Some(key)) = (
            value["timestamp"].as_str().and_then(parse_rfc3339),
            message["id"].as_str().or_else(|| value["uuid"].as_str()),
        ) else {
            out.skipped += 1;
            continue;
        };
        let counts = Counts {
            input: u64_field(usage, "input_tokens"),
            output: u64_field(usage, "output_tokens"),
            cache_read: u64_field(usage, "cache_read_input_tokens"),
            cache_write: u64_field(usage, "cache_creation_input_tokens"),
        };
        if counts.is_zero() {
            continue;
        }
        out.records.push(Record {
            service: ServiceId::Claude,
            key: key.to_owned(),
            ts,
            model: message["model"].as_str().unwrap_or("unknown").to_owned(),
            project: value["cwd"].as_str().unwrap_or(UNKNOWN_PROJECT).to_owned(),
            session: value["sessionId"].as_str().unwrap_or_default().to_owned(),
            counts,
        });
    }
    out
}

/// Codex rollout (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`).
///
/// - `session_meta` gives the session id and working directory.
/// - `turn_context` gives the model for the following events.
/// - `event_msg` with `token_count` carries `last_token_usage` for one model call.
///   `input_tokens` there includes `cached_input_tokens`, so the cached part is subtracted.
///   Repeated events with an unchanged `total_token_usage` are not new calls and are skipped.
///
/// `fallback_session` (the file stem) is used when the log has no `session_meta`.
pub fn parse_codex(content: &str, fallback_session: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut session = fallback_session.to_owned();
    let mut project = UNKNOWN_PROJECT.to_owned();
    let mut model = "unknown".to_owned();
    let mut last_total: Option<u64> = None;

    for line in content.lines() {
        let marker = if line.contains("\"token_count\"") {
            Marker::TokenCount
        } else if line.contains("\"session_meta\"") {
            Marker::SessionMeta
        } else if line.contains("\"turn_context\"") {
            Marker::TurnContext
        } else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            out.skipped += 1;
            continue;
        };
        let payload = &value["payload"];
        match marker {
            Marker::SessionMeta => {
                if let Some(id) = payload["id"].as_str() {
                    session = id.to_owned();
                }
                if let Some(cwd) = payload["cwd"].as_str() {
                    project = cwd.to_owned();
                }
            }
            Marker::TurnContext => {
                if let Some(name) = payload["model"].as_str() {
                    model = name.to_owned();
                }
                if let Some(cwd) = payload["cwd"].as_str() {
                    project = cwd.to_owned();
                }
            }
            Marker::TokenCount => {
                let info = &payload["info"];
                let last = &info["last_token_usage"];
                let total = info["total_token_usage"]["total_tokens"].as_u64();
                let (Some(ts), Some(total)) =
                    (value["timestamp"].as_str().and_then(parse_rfc3339), total)
                else {
                    continue;
                };
                if last_total == Some(total) {
                    continue;
                }
                last_total = Some(total);
                let input = u64_field(last, "input_tokens");
                let cached = u64_field(last, "cached_input_tokens").min(input);
                let counts = Counts {
                    input: input - cached,
                    output: u64_field(last, "output_tokens"),
                    cache_read: cached,
                    cache_write: 0,
                };
                if counts.is_zero() {
                    continue;
                }
                out.records.push(Record {
                    service: ServiceId::Codex,
                    key: format!("{session}:{total}"),
                    ts,
                    model: model.clone(),
                    project: project.clone(),
                    session: session.clone(),
                    counts,
                });
            }
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Marker {
    TokenCount,
    SessionMeta,
    TurnContext,
}

fn u64_field(value: &Value, name: &str) -> u64 {
    value[name].as_u64().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::dedupe;

    const CLAUDE_STREAM: &str = concat!(
        r#"{"type":"user","timestamp":"2026-12-09T10:00:00Z","message":{"content":"hi"}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-09T10:00:01Z","sessionId":"s1","cwd":"C:\\p","message":{"id":"m1","model":"claude-sonnet-5-5","usage":{"input_tokens":2,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":10}}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-09T10:00:02Z","sessionId":"s1","cwd":"C:\\p","message":{"id":"m1","model":"claude-sonnet-5-5","usage":{"input_tokens":2,"output_tokens":40,"cache_read_input_tokens":100,"cache_creation_input_tokens":10}}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-09T10:00:03Z","sessionId":"s1","cwd":"C:\\p","message":{"id":"m2","model":"<synthetic>","usage":{"input_tokens":0,"output_tokens":0}}}"#,
        "\n",
        "not json with \"usage\" in it\n",
    );

    #[test]
    fn claude_streamed_chunks_dedupe_to_final_usage() {
        let parsed = parse_claude(CLAUDE_STREAM);
        assert_eq!(parsed.skipped, 1);
        assert_eq!(
            parsed.records.len(),
            2,
            "zero-usage synthetic line is dropped"
        );
        let kept = dedupe(&parsed.records);
        let m1 = kept.iter().find(|r| r.key == "m1").unwrap();
        assert_eq!(
            m1.counts,
            Counts {
                input: 2,
                output: 40,
                cache_read: 100,
                cache_write: 10
            }
        );
        assert_eq!(m1.project, "C:\\p");
        assert_eq!(m1.session, "s1");
    }

    const CODEX_LOG: &str = concat!(
        r#"{"timestamp":"2026-12-10T16:42:26Z","type":"session_meta","payload":{"id":"sess-A","cwd":"C:\\work"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-10T16:42:27Z","type":"turn_context","payload":{"model":"gpt-5.5","cwd":"C:\\work"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-10T16:42:30Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":1000},"last_token_usage":{"input_tokens":800,"cached_input_tokens":500,"output_tokens":200,"reasoning_output_tokens":50}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-10T16:42:31Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":1000},"last_token_usage":{"input_tokens":800,"cached_input_tokens":500,"output_tokens":200}}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-10T16:43:00Z","type":"event_msg","payload":{"type":"token_count","info":null,"rate_limits":{}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-10T16:44:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":1500},"last_token_usage":{"input_tokens":600,"cached_input_tokens":0,"output_tokens":100}}}}"#,
        "\n",
    );

    #[test]
    fn codex_subtracts_cached_and_skips_repeats() {
        let parsed = parse_codex(CODEX_LOG, "fallback");
        assert_eq!(parsed.records.len(), 2);
        let first = &parsed.records[0];
        assert_eq!(
            first.counts,
            Counts {
                input: 300,
                output: 200,
                cache_read: 500,
                cache_write: 0
            }
        );
        assert_eq!(first.model, "gpt-5.5");
        assert_eq!(first.session, "sess-A");
        assert_eq!(first.project, "C:\\work");
        assert_eq!(first.ts, parse_rfc3339("2026-12-10T16:42:30Z").unwrap());
    }

    #[test]
    fn codex_without_session_meta_uses_fallback_session() {
        let log = r#"{"timestamp":"2026-12-10T16:44:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":7},"last_token_usage":{"input_tokens":5,"output_tokens":2}}}}"#;
        let parsed = parse_codex(log, "rollout-x");
        assert_eq!(parsed.records[0].session, "rollout-x");
        assert_eq!(parsed.records[0].project, UNKNOWN_PROJECT);
        assert_eq!(parsed.records[0].model, "unknown");
    }
}
