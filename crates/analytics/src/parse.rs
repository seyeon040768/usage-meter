//! Turns the text of one session log into usage records.
//!
//! Lines are pre-filtered by substring before JSON parsing: the Codex logs are hundreds of
//! megabytes and most lines carry no usage data.

use std::collections::HashMap;

use serde_json::Value;
use usage_meter_core::model::{ServiceId, parse_rfc3339};

use crate::classify::{Intent, classify_prompt};
use crate::record::{Counts, Record, ToolUse, UNKNOWN_PROJECT, detail_text};

#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub records: Vec<Record>,
    /// Lines that contained usage markers but were not valid JSON or had an unexpected shape.
    pub skipped: u32,
}

/// Tracks the user prompt that the following model calls belong to.
#[derive(Default)]
struct Turns {
    index: u32,
    intent: Intent,
}

impl Turns {
    fn start(&mut self, prompt: &str) {
        self.index += 1;
        self.intent = classify_prompt(prompt);
    }
}

/// Claude Code transcript (`~/.claude/projects/**/*.jsonl`).
///
/// Usage sits on `assistant` lines as `message.usage`. A streamed response is logged once per
/// chunk with the same `message.id`; `dedupe` later keeps the final one.
///
/// A user line with text starts a new turn (`meta` lines and tool results do not). `tool_use`
/// blocks on assistant lines become `ToolUse`s; a `tool_result` with `is_error` marks its call
/// as failed, in the record that made the call.
pub fn parse_claude(content: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut turns = Turns::default();
    // tool_use id -> (index into out.records, index into that record's tools)
    let mut pending: HashMap<String, (usize, usize)> = HashMap::new();

    for line in content.lines() {
        if !line.contains("\"usage\"")
            && !line.contains("\"user\"")
            && !line.contains("\"tool_result\"")
        {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            out.skipped += 1;
            continue;
        };
        match value["type"].as_str() {
            Some("user") => {
                if value["isMeta"].as_bool() == Some(true) {
                    continue;
                }
                let content = &value["message"]["content"];
                if let Some(text) = content.as_str() {
                    turns.start(text);
                } else if let Some(blocks) = content.as_array() {
                    mark_tool_failures(blocks, &pending, &mut out.records);
                    let text: String = blocks
                        .iter()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if !text.is_empty() {
                        turns.start(&text);
                    }
                }
            }
            Some("assistant") => {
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
                let tools = claude_tools(&message["content"]);
                let record_index = out.records.len();
                for (tool_index, tool) in tools.iter().enumerate() {
                    pending.insert(tool.id.clone(), (record_index, tool_index));
                }
                out.records.push(Record {
                    service: ServiceId::Claude,
                    key: key.to_owned(),
                    ts,
                    model: message["model"].as_str().unwrap_or("unknown").to_owned(),
                    project: value["cwd"].as_str().unwrap_or(UNKNOWN_PROJECT).to_owned(),
                    session: value["sessionId"].as_str().unwrap_or_default().to_owned(),
                    counts,
                    turn: turns.index,
                    intent: turns.intent,
                    tools,
                });
            }
            _ => {}
        }
    }
    out
}

/// Reads the `tool_use` blocks of one assistant message.
fn claude_tools(content: &Value) -> Vec<ToolUse> {
    let Some(blocks) = content.as_array() else {
        return Vec::new();
    };
    blocks
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .filter_map(|b| {
            let name = b["name"].as_str()?;
            Some(ToolUse {
                id: b["id"].as_str()?.to_owned(),
                name: name.to_owned(),
                detail: claude_detail(&b["input"]),
                failed: false,
            })
        })
        .collect()
}

/// The first of these input fields that is present: the command, file, path, pattern or URL.
fn claude_detail(input: &Value) -> String {
    ["command", "file_path", "path", "pattern", "url"]
        .iter()
        .find_map(|key| input[*key].as_str())
        .map(detail_text)
        .unwrap_or_default()
}

fn mark_tool_failures(
    blocks: &[Value],
    pending: &HashMap<String, (usize, usize)>,
    records: &mut [Record],
) {
    for block in blocks.iter().filter(|b| b["type"] == "tool_result") {
        if block["is_error"].as_bool() != Some(true) {
            continue;
        }
        if let Some(id) = block["tool_use_id"].as_str()
            && let Some(&(record, tool)) = pending.get(id)
            && let Some(tool) = records.get_mut(record).and_then(|r| r.tools.get_mut(tool))
        {
            tool.failed = true;
        }
    }
}

/// Codex rollout (`~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl`).
///
/// - `session_meta` gives the session id and working directory.
/// - `turn_context` gives the model for the following events.
/// - `response_item` `message` with role `user` starts a turn (injected instruction text is skipped).
/// - `event_msg` with `token_count` carries `last_token_usage` for one model call.
///   `input_tokens` there includes `cached_input_tokens`, so the cached part is subtracted.
///   Repeated events with an unchanged `total_token_usage` are not new calls and are skipped.
/// - Tool calls (`function_call`, `custom_tool_call`) are attached to the next usage record.
///   Their failure status is not reported in these logs, so `failed` stays false.
///
/// `fallback_session` (the file stem) is used when the log has no `session_meta`.
pub fn parse_codex(content: &str, fallback_session: &str) -> Parsed {
    let mut out = Parsed::default();
    let mut session = fallback_session.to_owned();
    let mut project = UNKNOWN_PROJECT.to_owned();
    let mut model = "unknown".to_owned();
    let mut last_total: Option<u64> = None;
    let mut turns = Turns::default();
    let mut pending_tools: Vec<ToolUse> = Vec::new();

    for line in content.lines() {
        let marker = if line.contains("\"token_count\"") {
            Marker::TokenCount
        } else if line.contains("\"session_meta\"") {
            Marker::SessionMeta
        } else if line.contains("\"turn_context\"") {
            Marker::TurnContext
        } else if line.contains("\"message\"") && line.contains("\"user\"") {
            Marker::UserMessage
        } else if line.contains("\"function_call\"") || line.contains("\"custom_tool_call\"") {
            Marker::ToolCall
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
            Marker::UserMessage => {
                if payload["type"] != "message" || payload["role"] != "user" {
                    continue;
                }
                let text: String = payload["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|b| b["type"] == "input_text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !is_injected_context(&text) {
                    turns.start(&text);
                }
            }
            Marker::ToolCall => {
                if let Some(tool) = codex_tool(payload) {
                    pending_tools.push(tool);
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
                    turn: turns.index,
                    intent: turns.intent,
                    tools: std::mem::take(&mut pending_tools),
                });
            }
        }
    }
    out
}

/// Codex writes its own instructions and environment notes as user-role messages. They are not
/// prompts the user typed.
fn is_injected_context(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.is_empty() || trimmed.starts_with('<') || trimmed.starts_with("# AGENTS.md")
}

/// One Codex tool call. The name is prefixed with its namespace when it has one.
fn codex_tool(payload: &Value) -> Option<ToolUse> {
    let name = payload["name"].as_str()?;
    let name = match payload["namespace"].as_str() {
        Some(ns) if !ns.is_empty() => format!("{ns}.{name}"),
        _ => name.to_owned(),
    };
    let raw = payload["arguments"]
        .as_str()
        .or_else(|| payload["input"].as_str())
        .unwrap_or_default();
    Some(ToolUse {
        id: payload["call_id"]
            .as_str()
            .or_else(|| payload["id"].as_str())
            .unwrap_or_default()
            .to_owned(),
        name,
        detail: detail_text(raw),
        failed: false,
    })
}

#[derive(Clone, Copy)]
enum Marker {
    TokenCount,
    SessionMeta,
    TurnContext,
    UserMessage,
    ToolCall,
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

    /// Two tool calls for one streamed response, split across chunks, one of them failing.
    const CLAUDE_TOOLS: &str = concat!(
        r#"{"type":"user","timestamp":"2026-12-09T10:00:00Z","sessionId":"s1","message":{"content":"fix the crash"}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-09T10:00:01Z","sessionId":"s1","message":{"id":"m1","model":"claude-sonnet-5-5","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"a.rs"}}],"usage":{"input_tokens":1,"output_tokens":3}}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-09T10:00:02Z","sessionId":"s1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-09T10:00:03Z","sessionId":"s1","message":{"id":"m2","model":"claude-sonnet-5-5","content":[{"type":"tool_use","id":"t2","name":"Bash","input":{"command":"cargo test"}}],"usage":{"input_tokens":1,"output_tokens":3}}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-09T10:00:04Z","sessionId":"s1","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":"failed"}]}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-09T10:01:00Z","sessionId":"s1","isMeta":true,"message":{"content":"<command-name>x</command-name>"}}"#,
        "\n",
    );

    #[test]
    fn claude_turns_tools_and_failures() {
        let parsed = parse_claude(CLAUDE_TOOLS);
        assert_eq!(parsed.records.len(), 2);
        let first = &parsed.records[0];
        assert_eq!(first.turn, 1);
        assert_eq!(first.intent, Intent::Debugging);
        assert_eq!(first.tools.len(), 1);
        assert_eq!(first.tools[0].name, "Read");
        assert_eq!(first.tools[0].detail, "a.rs");
        assert!(!first.tools[0].failed);
        let second = &parsed.records[1];
        assert_eq!(second.turn, 1, "tool results do not start a turn");
        assert_eq!(second.tools[0].detail, "cargo test");
        assert!(second.tools[0].failed);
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

    #[test]
    fn codex_turns_skip_injected_context_and_attach_tools() {
        let log = concat!(
            r##"{"timestamp":"2026-12-10T16:40:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md instructions for repo"}]}}"##,
            "\n",
            r#"{"timestamp":"2026-12-10T16:41:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"add a settings tab"}]}}"#,
            "\n",
            r#"{"timestamp":"2026-12-10T16:41:05Z","type":"response_item","payload":{"type":"function_call","name":"js","namespace":"mcp__repl","call_id":"c1","arguments":"{\"code\":\"1\"}"}}"#,
            "\n",
            r#"{"timestamp":"2026-12-10T16:41:06Z","type":"response_item","payload":{"type":"custom_tool_call","name":"exec","call_id":"c2","input":"ls -la"}}"#,
            "\n",
            r#"{"timestamp":"2026-12-10T16:42:30Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":9},"last_token_usage":{"input_tokens":5,"output_tokens":2}}}}"#,
            "\n",
        );
        let parsed = parse_codex(log, "rollout-x");
        assert_eq!(parsed.records.len(), 1);
        let record = &parsed.records[0];
        assert_eq!(record.turn, 1, "the AGENTS.md message is not a prompt");
        assert_eq!(record.intent, Intent::Feature);
        let names: Vec<&str> = record.tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["mcp__repl.js", "exec"]);
        assert_eq!(record.tools[1].detail, "ls -la");
    }
}
