//! Finds likely waste in the logged usage. Pure functions, no I/O.
//!
//! Each rule is a heuristic over the logs and states its own threshold. Only one rule gives a
//! saving in dollars (`PremiumModelForSimpleTurns`), and only because it can be priced from the
//! logged tokens: the same tokens at the reference model's price. The others report a count
//! and leave `est_saving_usd` empty, since a percentage would be invented.

use std::collections::HashMap;

use usage_meter_core::model::ServiceId;

use crate::aggregate::{TurnKey, UniqueCall, unique_tools};
use crate::classify::{Activity, Intent, classify_turn};
use crate::pricing;
use crate::record::{Counts, Record, ToolUse, dedupe};

/// Reads of one file within one session at or above this count are reported.
const REREAD_MIN: u64 = 5;
/// Sessions with at least this many input-side tokens are checked for cache hits.
const CACHE_MIN_INPUT_TOKENS: u64 = 1_000_000;
/// Cache reads below this share of the input-side tokens are reported.
const CACHE_HIT_FLOOR: f64 = 0.5;
/// Consecutive failed tool calls within one turn at or above this count are reported.
const FAILURE_RUN_MIN: u64 = 3;
/// Sessions with at least this many calls are checked for context size.
const CONTEXT_MIN_CALLS: u64 = 20;
/// Average input-side tokens per call above this are reported.
const CONTEXT_AVG_TOKENS: u64 = 200_000;
/// Price used for the "what it would have cost" side of the premium-model saving.
const REFERENCE_MODEL: &str = "claude-sonnet-5-5";
/// Activities that rarely need the most capable model.
const SIMPLE_ACTIVITIES: [Activity; 4] = [
    Activity::Explore,
    Activity::Git,
    Activity::Conversation,
    Activity::BuildDeploy,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// The same file was read many times in one session.
    RepeatedRead,
    /// A session with a large input had few cache reads.
    LowCacheHit,
    /// Calls on the most expensive models in turns whose activity is simple. Saving: the cost
    /// difference against `REFERENCE_MODEL` for the same tokens.
    PremiumModelForSimpleTurns,
    /// Several failed tool calls in a row within one turn.
    FailureLoop,
    /// Sessions whose calls average a very large input.
    LargeContext,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: Kind,
    /// What the finding is about: a file, a session, a turn or a model. Sessions are shortened.
    pub subject: String,
    /// What the rule counted: reads, calls, records or the length of the failure run.
    pub count: u64,
    /// Estimated saving in USD at API rates. Only set for `PremiumModelForSimpleTurns`.
    pub est_saving_usd: Option<f64>,
}

/// Runs every rule over `records` (already filtered to the period and service of interest).
/// Findings come back with the largest estimated saving first, then the largest count.
pub fn analyze<'a>(records: impl IntoIterator<Item = &'a Record>) -> Vec<Finding> {
    let refs: Vec<&Record> = records.into_iter().collect();
    let kept = dedupe(refs.iter().copied());
    let calls = unique_tools(&refs);

    let mut findings = Vec::new();
    findings.extend(repeated_reads(&calls));
    findings.extend(low_cache_hit(&kept));
    findings.extend(premium_for_simple_turns(&kept, &calls));
    findings.extend(failure_loops(&calls));
    findings.extend(large_context(&kept));

    findings.sort_by(|a, b| {
        b.est_saving_usd
            .unwrap_or(0.0)
            .total_cmp(&a.est_saving_usd.unwrap_or(0.0))
            .then_with(|| b.count.cmp(&a.count))
            .then_with(|| a.subject.cmp(&b.subject))
    });
    findings
}

fn session_label(service: ServiceId, session: &str) -> String {
    let short: String = session.chars().take(8).collect();
    format!("{} {short}", service.label())
}

fn repeated_reads(calls: &[UniqueCall]) -> Vec<Finding> {
    let mut reads: HashMap<(ServiceId, &str, &str), u64> = HashMap::new();
    for ((service, session, _), tool) in calls {
        if tool.name == "Read" && !tool.detail.is_empty() {
            *reads
                .entry((*service, session.as_str(), tool.detail.as_str()))
                .or_default() += 1;
        }
    }
    reads
        .into_iter()
        .filter(|(_, count)| *count >= REREAD_MIN)
        .map(|((service, session, file), count)| Finding {
            kind: Kind::RepeatedRead,
            subject: format!("{} · {file}", session_label(service, session)),
            count,
            est_saving_usd: None,
        })
        .collect()
}

fn low_cache_hit(kept: &[&Record]) -> Vec<Finding> {
    let mut sessions: HashMap<(ServiceId, &str), (Counts, u64)> = HashMap::new();
    for record in kept {
        let (counts, calls) = sessions
            .entry((record.service, record.session.as_str()))
            .or_default();
        counts.add(&record.counts);
        *calls += 1;
    }
    sessions
        .into_iter()
        .filter_map(|((service, session), (counts, calls))| {
            let input_side = input_side_tokens(&counts);
            let hit_share = counts.cache_read as f64 / input_side as f64;
            (input_side >= CACHE_MIN_INPUT_TOKENS && hit_share < CACHE_HIT_FLOOR).then(|| Finding {
                kind: Kind::LowCacheHit,
                subject: session_label(service, session),
                count: calls,
                est_saving_usd: None,
            })
        })
        .collect()
}

fn premium_for_simple_turns(kept: &[&Record], calls: &[UniqueCall]) -> Vec<Finding> {
    let mut tools_by_turn: HashMap<TurnKey, Vec<ToolUse>> = HashMap::new();
    for (key, tool) in calls {
        tools_by_turn
            .entry(key.clone())
            .or_default()
            .push(tool.clone());
    }
    let mut intent_by_turn: HashMap<TurnKey, Intent> = HashMap::new();
    for record in kept {
        intent_by_turn.insert(turn_key(record), record.intent);
    }
    let activity_of = |record: &Record| {
        let key = turn_key(record);
        let tools = tools_by_turn
            .get(&key)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let intent = intent_by_turn.get(&key).copied().unwrap_or_default();
        classify_turn(intent, tools)
    };

    // model -> (records, saving in USD)
    let mut premium: HashMap<&str, (u64, f64)> = HashMap::new();
    for record in kept {
        if !is_premium(&record.model) || !SIMPLE_ACTIVITIES.contains(&activity_of(record)) {
            continue;
        }
        let (Some(actual), Some(reference)) = (
            pricing::cost_usd(&record.model, &record.counts),
            pricing::cost_usd(REFERENCE_MODEL, &record.counts),
        ) else {
            continue;
        };
        let entry = premium.entry(record.model.as_str()).or_default();
        entry.0 += 1;
        entry.1 += (actual - reference).max(0.0);
    }
    premium
        .into_iter()
        .map(|(model, (count, saving))| Finding {
            kind: Kind::PremiumModelForSimpleTurns,
            subject: model.to_owned(),
            count,
            est_saving_usd: Some(saving),
        })
        .collect()
}

fn failure_loops(calls: &[UniqueCall]) -> Vec<Finding> {
    // turn -> (current run of failures, longest run)
    let mut runs: HashMap<TurnKey, (u64, u64)> = HashMap::new();
    for (key, tool) in calls {
        let (current, longest) = runs.entry(key.clone()).or_default();
        *current = if tool.failed { *current + 1 } else { 0 };
        *longest = (*longest).max(*current);
    }
    runs.into_iter()
        .filter(|(_, (_, longest))| *longest >= FAILURE_RUN_MIN)
        .map(|((service, session, turn), (_, longest))| Finding {
            kind: Kind::FailureLoop,
            subject: format!("{} · turn {turn}", session_label(service, &session)),
            count: longest,
            est_saving_usd: None,
        })
        .collect()
}

fn large_context(kept: &[&Record]) -> Vec<Finding> {
    let mut sessions: HashMap<(ServiceId, &str), (u64, u64)> = HashMap::new();
    for record in kept {
        let (input, calls) = sessions
            .entry((record.service, record.session.as_str()))
            .or_default();
        *input += input_side_tokens(&record.counts);
        *calls += 1;
    }
    sessions
        .into_iter()
        .filter(|(_, (_, calls))| *calls >= CONTEXT_MIN_CALLS)
        .filter(|(_, (input, calls))| input / calls > CONTEXT_AVG_TOKENS)
        .map(|((service, session), (_, calls))| Finding {
            kind: Kind::LargeContext,
            subject: session_label(service, session),
            count: calls,
            est_saving_usd: None,
        })
        .collect()
}

fn turn_key(record: &Record) -> TurnKey {
    (record.service, record.session.clone(), record.turn)
}

/// Prompt-side tokens of one call: everything except the output.
fn input_side_tokens(counts: &Counts) -> u64 {
    counts.input + counts.cache_read + counts.cache_write
}

fn is_premium(model: &str) -> bool {
    model.starts_with("claude-opus") || model.starts_with("claude-fable")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(key: &str, turn: u32, model: &str, counts: Counts) -> Record {
        Record {
            service: ServiceId::Claude,
            key: key.to_owned(),
            ts: 1_000_000,
            model: model.to_owned(),
            project: "p".to_owned(),
            session: "s".to_owned(),
            counts,
            turn,
            intent: Intent::Other,
            tools: Vec::new(),
        }
    }

    fn tokens(input: u64, output: u64, cache_read: u64) -> Counts {
        Counts {
            input,
            output,
            cache_read,
            cache_write: 0,
        }
    }

    fn tool(id: &str, name: &str, detail: &str, failed: bool) -> ToolUse {
        ToolUse {
            id: id.to_owned(),
            name: name.to_owned(),
            detail: detail.to_owned(),
            failed,
        }
    }

    fn of_kind(findings: &[Finding], kind: Kind) -> Vec<&Finding> {
        findings.iter().filter(|f| f.kind == kind).collect()
    }

    #[test]
    fn repeated_reads_need_five_reads_of_one_file() {
        let reads = |n: usize| {
            let mut r = record("a", 1, "claude-sonnet-5-5", tokens(1, 1, 0));
            r.tools = (0..n)
                .map(|i| tool(&format!("t{i}"), "Read", "a.rs", false))
                .collect();
            vec![r]
        };
        assert_eq!(of_kind(&analyze(&reads(5)), Kind::RepeatedRead).len(), 1);
        assert!(of_kind(&analyze(&reads(4)), Kind::RepeatedRead).is_empty());
    }

    #[test]
    fn low_cache_hit_needs_large_input_and_low_share() {
        let low = vec![record(
            "a",
            1,
            "claude-sonnet-5-5",
            tokens(2_000_000, 1, 100_000),
        )];
        assert_eq!(of_kind(&analyze(&low), Kind::LowCacheHit).len(), 1);
        let high = vec![record(
            "a",
            1,
            "claude-sonnet-5-5",
            tokens(100_000, 1, 1_900_000),
        )];
        assert!(of_kind(&analyze(&high), Kind::LowCacheHit).is_empty());
    }

    #[test]
    fn premium_model_on_simple_turn_gets_priced_saving() {
        // Opus 5.5 is $4/M input, Sonnet 5.5 is $2/M: 1M input tokens save $2.
        let simple = vec![record("a", 1, "claude-opus-5-5", tokens(1_000_000, 0, 0))];
        let findings = analyze(&simple);
        let premium = of_kind(&findings, Kind::PremiumModelForSimpleTurns);
        assert_eq!(premium.len(), 1);
        assert_eq!(premium[0].count, 1);
        let saving = premium[0].est_saving_usd.unwrap();
        assert!((saving - 2.0).abs() < 1e-9, "saving was {saving}");
    }

    #[test]
    fn premium_model_on_editing_turn_is_not_reported() {
        let mut edit = record("a", 1, "claude-opus-5-5", tokens(1_000_000, 0, 0));
        edit.tools = vec![tool("t1", "Edit", "a.rs", false)];
        edit.intent = Intent::Feature;
        let findings = analyze(&[edit]);
        assert!(of_kind(&findings, Kind::PremiumModelForSimpleTurns).is_empty());
    }

    #[test]
    fn failure_loop_is_consecutive_failures_within_a_turn() {
        let mut looping = record("a", 1, "claude-sonnet-5-5", tokens(1, 1, 0));
        looping.tools = vec![
            tool("t1", "Bash", "cargo build", true),
            tool("t2", "Bash", "cargo build", true),
            tool("t3", "Bash", "cargo build", true),
        ];
        assert_eq!(of_kind(&analyze(&[looping]), Kind::FailureLoop).len(), 1);

        let mut broken = record("b", 1, "claude-sonnet-5-5", tokens(1, 1, 0));
        broken.tools = vec![
            tool("t1", "Bash", "x", true),
            tool("t2", "Bash", "x", false),
            tool("t3", "Bash", "x", true),
            tool("t4", "Bash", "x", true),
        ];
        assert!(of_kind(&analyze(&[broken]), Kind::FailureLoop).is_empty());
    }

    #[test]
    fn large_context_needs_many_calls_and_big_average() {
        let big = |n: usize| -> Vec<Record> {
            (0..n)
                .map(|i| {
                    record(
                        &format!("m{i}"),
                        1,
                        "claude-sonnet-5-5",
                        tokens(300_000, 1, 0),
                    )
                })
                .collect()
        };
        assert_eq!(of_kind(&analyze(&big(20)), Kind::LargeContext).len(), 1);
        assert!(of_kind(&analyze(&big(19)), Kind::LargeContext).is_empty());
    }

    #[test]
    fn findings_sorted_by_saving_then_count() {
        let mut edit = record("a", 1, "claude-opus-5-5", tokens(1_000_000, 0, 0));
        edit.intent = Intent::Explore;
        let findings = analyze(&[edit]);
        assert!(
            findings.windows(2).all(|w| {
                w[0].est_saving_usd.unwrap_or(0.0) >= w[1].est_saving_usd.unwrap_or(0.0)
            })
        );
    }
}
