//! Turns records into the figures the settings tab shows. Pure functions, no I/O.

use std::collections::{BTreeMap, HashMap};

use jiff::tz::TimeZone;
use serde::Serialize;
use usage_meter_core::model::{ServiceId, UnixSecs};

use crate::classify::{Activity, classify_turn, is_one_shot};
use crate::pricing;
use crate::record::{Counts, Record, ToolUse, dedupe};

/// Session rows are capped so the table stays small.
pub const MAX_SESSION_ROWS: usize = 200;

/// Prefix of MCP tool names, as Claude Code writes them: `mcp__<server>__<tool>`.
const MCP_PREFIX: &str = "mcp__";
/// Tool name of the shell tool in Claude Code logs; its detail is the command.
const CLAUDE_SHELL: &str = "Bash";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// Only records at or after this time.
    pub since: Option<UnixSecs>,
    /// `None` = every service.
    pub service: Option<ServiceId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub totals: Counts,
    pub session_count: usize,
    /// Estimated API cost of the priced records.
    pub cost_usd: f64,
    /// Tokens whose model has no price in `pricing`; they are not part of `cost_usd`.
    pub unpriced_tokens: u64,
    /// Ascending by local date.
    pub daily: Vec<DayRow>,
    /// Descending by total tokens.
    pub models: Vec<GroupRow>,
    pub projects: Vec<GroupRow>,
    /// Newest first, at most `MAX_SESSION_ROWS`.
    pub sessions: Vec<SessionRow>,
    /// Descending by total tokens. One row per activity that occurred.
    pub activities: Vec<ActivityRow>,
    /// Descending by call count.
    pub tools: Vec<ToolRow>,
    /// MCP calls grouped by server. Descending by call count.
    pub mcp_servers: Vec<ToolRow>,
    /// Shell commands grouped by their first word. Descending by call count.
    pub shell_commands: Vec<ToolRow>,
    /// Tokens per local hour of day, index 0 = 00:00–00:59.
    pub by_hour: [Counts; 24],
    /// Tokens per local weekday, index 0 = Monday.
    pub by_weekday: [Counts; 7],
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DayRow {
    /// Local date, `YYYY-MM-DD`.
    pub day: String,
    pub counts: Counts,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GroupRow {
    pub name: String,
    pub counts: Counts,
    pub cost_usd: f64,
    pub unpriced_tokens: u64,
    /// Turns that edited files. A turn is attributed to the model of its latest call.
    pub edit_turns: usize,
    /// Of `edit_turns`, the turns that finished without a failed tool or a repeated edit.
    pub one_shot_turns: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub service: ServiceId,
    pub session: String,
    pub project: String,
    pub model: String,
    /// Local time of the first record, `YYYY-MM-DD HH:MM`.
    pub started: String,
    pub counts: Counts,
    pub cost_usd: f64,
    pub unpriced_tokens: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActivityRow {
    pub activity: Activity,
    pub turns: usize,
    pub counts: Counts,
    pub cost_usd: f64,
    pub unpriced_tokens: u64,
    pub edit_turns: usize,
    pub one_shot_turns: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ToolRow {
    pub name: String,
    pub calls: u64,
    pub failures: u64,
}

/// Totals of one time range, used for the "previous period" comparison.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub counts: Counts,
    pub cost_usd: f64,
    pub unpriced_tokens: u64,
}

pub fn build(records: &[Record], query: &Query) -> Report {
    let filtered = in_scope(records, query.service, query.since, None);
    let kept = dedupe(filtered.iter().copied());

    let mut report = Report::default();
    let mut daily: BTreeMap<String, Counts> = BTreeMap::new();
    let mut models: HashMap<String, GroupRow> = HashMap::new();
    let mut projects: HashMap<String, GroupRow> = HashMap::new();
    let mut sessions: HashMap<(ServiceId, String), SessionAcc> = HashMap::new();

    for record in &kept {
        let cost = pricing::cost_usd(&record.model, &record.counts);
        let priced_cost = cost.unwrap_or(0.0);
        let unpriced = if cost.is_none() {
            record.counts.total()
        } else {
            0
        };

        report.totals.add(&record.counts);
        report.cost_usd += priced_cost;
        report.unpriced_tokens += unpriced;

        if let Some(dt) = local_datetime(record.ts) {
            report.by_hour[dt.hour() as usize].add(&record.counts);
            report.by_weekday[dt.weekday().to_monday_zero_offset() as usize].add(&record.counts);
        }
        daily
            .entry(local_day(record.ts))
            .or_default()
            .add(&record.counts);
        add_group(&mut models, &record.model, record, priced_cost, unpriced);
        add_group(
            &mut projects,
            &record.project,
            record,
            priced_cost,
            unpriced,
        );

        sessions
            .entry((record.service, record.session.clone()))
            .or_insert_with(|| SessionAcc::new(record))
            .add(record, priced_cost, unpriced);
    }

    let calls = unique_tools(&filtered);
    let turns = build_turns(&kept, &filtered, &calls);
    report.activities = activity_rows(&turns, &mut models);
    report.tools = tool_rows_by(&calls, |tool| Some(tool.name.clone()));
    report.mcp_servers = tool_rows_by(&calls, mcp_server);
    report.shell_commands = tool_rows_by(&calls, shell_command_name);

    report.session_count = sessions.len();
    report.daily = daily
        .into_iter()
        .map(|(day, counts)| DayRow { day, counts })
        .collect();
    report.models = sorted_groups(models);
    report.projects = sorted_groups(projects);

    let mut session_rows: Vec<SessionAcc> = sessions.into_values().collect();
    session_rows.sort_by_key(|session| std::cmp::Reverse(session.first_ts));
    report.sessions = session_rows
        .into_iter()
        .take(MAX_SESSION_ROWS)
        .map(SessionAcc::into_row)
        .collect();
    report
}

/// Cost and tokens of the records in `[since, until)`, for comparing with the current period.
pub fn summarize(
    records: &[Record],
    service: Option<ServiceId>,
    since: Option<UnixSecs>,
    until: Option<UnixSecs>,
) -> Summary {
    let mut summary = Summary::default();
    for record in dedupe(in_scope(records, service, since, until)) {
        let cost = pricing::cost_usd(&record.model, &record.counts);
        summary.counts.add(&record.counts);
        summary.cost_usd += cost.unwrap_or(0.0);
        if cost.is_none() {
            summary.unpriced_tokens += record.counts.total();
        }
    }
    summary
}

fn in_scope(
    records: &[Record],
    service: Option<ServiceId>,
    since: Option<UnixSecs>,
    until: Option<UnixSecs>,
) -> Vec<&Record> {
    records
        .iter()
        .filter(|r| service.is_none_or(|s| s == r.service))
        .filter(|r| since.is_none_or(|since| r.ts >= since))
        .filter(|r| until.is_none_or(|until| r.ts < until))
        .collect()
}

/// One user turn of one session, gathered from its deduplicated usage and its tool calls.
struct Turn {
    intent: crate::classify::Intent,
    model: String,
    last_ts: UnixSecs,
    counts: Counts,
    cost_usd: f64,
    unpriced_tokens: u64,
    tools: Vec<ToolUse>,
}

/// A tool call with the turn it belongs to: `(service, session, turn)`.
pub(crate) type TurnKey = (ServiceId, String, u32);
pub(crate) type UniqueCall = (TurnKey, ToolUse);

/// Groups usage by turn. Tools come from `calls`, built from every raw record, not the
/// deduplicated ones, because streamed chunks of one response can each carry different tool calls.
fn build_turns(kept: &[&Record], filtered: &[&Record], calls: &[UniqueCall]) -> Vec<Turn> {
    let mut turns: HashMap<TurnKey, Turn> = HashMap::new();
    for record in filtered {
        turns
            .entry((record.service, record.session.clone(), record.turn))
            .or_insert_with(|| Turn {
                intent: record.intent,
                model: String::new(),
                last_ts: UnixSecs::MIN,
                counts: Counts::default(),
                cost_usd: 0.0,
                unpriced_tokens: 0,
                tools: Vec::new(),
            });
    }
    for record in kept {
        let turn = turns
            .get_mut(&(record.service, record.session.clone(), record.turn))
            .expect("every kept record is also in the filtered set");
        let cost = pricing::cost_usd(&record.model, &record.counts);
        turn.counts.add(&record.counts);
        turn.cost_usd += cost.unwrap_or(0.0);
        if cost.is_none() {
            turn.unpriced_tokens += record.counts.total();
        }
        if record.ts >= turn.last_ts {
            turn.last_ts = record.ts;
            turn.model = record.model.clone();
        }
    }
    for (key, tool) in calls {
        if let Some(turn) = turns.get_mut(key) {
            turn.tools.push(tool.clone());
        }
    }
    turns.into_values().collect()
}

fn activity_rows(turns: &[Turn], models: &mut HashMap<String, GroupRow>) -> Vec<ActivityRow> {
    let mut rows: HashMap<Activity, ActivityRow> = HashMap::new();
    for turn in turns {
        let activity = classify_turn(turn.intent, &turn.tools);
        let row = rows.entry(activity).or_insert_with(|| ActivityRow {
            activity,
            turns: 0,
            counts: Counts::default(),
            cost_usd: 0.0,
            unpriced_tokens: 0,
            edit_turns: 0,
            one_shot_turns: 0,
        });
        row.turns += 1;
        row.counts.add(&turn.counts);
        row.cost_usd += turn.cost_usd;
        row.unpriced_tokens += turn.unpriced_tokens;

        let one_shot = is_one_shot(&turn.tools);
        if let Some(one_shot) = one_shot {
            row.edit_turns += 1;
            row.one_shot_turns += usize::from(one_shot);
            // A model row only exists for models that have usage; a turn with no usage adds none.
            if let Some(group) = models.get_mut(&turn.model) {
                group.edit_turns += 1;
                group.one_shot_turns += usize::from(one_shot);
            }
        }
    }
    let mut rows: Vec<ActivityRow> = rows.into_values().collect();
    rows.sort_by(|a, b| {
        b.counts
            .total()
            .cmp(&a.counts.total())
            .then_with(|| a.activity.cmp(&b.activity))
    });
    rows
}

/// Each tool call once per `(service, session, call id)`. A call present in several chunks counts
/// once and is failed if any copy says so. Calls without an id are kept one by one.
pub(crate) fn unique_tools(records: &[&Record]) -> Vec<UniqueCall> {
    let mut index: HashMap<(ServiceId, &str, String), usize> = HashMap::new();
    let mut out: Vec<UniqueCall> = Vec::new();
    for record in records {
        for (position, tool) in record.tools.iter().enumerate() {
            let id = if tool.id.is_empty() {
                format!("{}#{position}", record.key)
            } else {
                tool.id.clone()
            };
            match index.get(&(record.service, record.session.as_str(), id.clone())) {
                Some(&slot) => out[slot].1.failed |= tool.failed,
                None => {
                    index.insert((record.service, record.session.as_str(), id), out.len());
                    out.push((
                        (record.service, record.session.clone(), record.turn),
                        tool.clone(),
                    ));
                }
            }
        }
    }
    out
}

/// Call counts per group name; `group` returns `None` for calls that belong to no group.
fn tool_rows_by(calls: &[UniqueCall], group: impl Fn(&ToolUse) -> Option<String>) -> Vec<ToolRow> {
    let mut rows: HashMap<String, ToolRow> = HashMap::new();
    for (_, tool) in calls {
        let Some(name) = group(tool) else {
            continue;
        };
        let row = rows.entry(name.clone()).or_insert_with(|| ToolRow {
            name,
            calls: 0,
            failures: 0,
        });
        row.calls += 1;
        row.failures += u64::from(tool.failed);
    }
    let mut rows: Vec<ToolRow> = rows.into_values().collect();
    rows.sort_by(|a, b| b.calls.cmp(&a.calls).then_with(|| a.name.cmp(&b.name)));
    rows
}

/// Server part of an MCP tool name: `mcp__github__create_issue` -> `github`. Codex writes
/// namespaced tools as `mcp__server.tool`, which gives `server` too.
fn mcp_server(tool: &ToolUse) -> Option<String> {
    let rest = tool.name.strip_prefix(MCP_PREFIX)?;
    let server = match rest.find("__") {
        Some(end) => &rest[..end],
        None => rest.split('.').next().unwrap_or(rest),
    };
    (!server.is_empty()).then(|| server.to_owned())
}

/// First word of a Claude Code shell command: `cargo test -p x` -> `cargo`.
fn shell_command_name(tool: &ToolUse) -> Option<String> {
    if tool.name != CLAUDE_SHELL {
        return None;
    }
    tool.detail.split_whitespace().next().map(str::to_owned)
}

fn add_group(
    groups: &mut HashMap<String, GroupRow>,
    name: &str,
    record: &Record,
    cost: f64,
    unpriced: u64,
) {
    let row = groups.entry(name.to_owned()).or_insert_with(|| GroupRow {
        name: name.to_owned(),
        counts: Counts::default(),
        cost_usd: 0.0,
        unpriced_tokens: 0,
        edit_turns: 0,
        one_shot_turns: 0,
    });
    row.counts.add(&record.counts);
    row.cost_usd += cost;
    row.unpriced_tokens += unpriced;
}

fn sorted_groups(groups: HashMap<String, GroupRow>) -> Vec<GroupRow> {
    let mut rows: Vec<GroupRow> = groups.into_values().collect();
    rows.sort_by(|a, b| {
        b.counts
            .total()
            .cmp(&a.counts.total())
            .then_with(|| a.name.cmp(&b.name))
    });
    rows
}

struct SessionAcc {
    service: ServiceId,
    session: String,
    project: String,
    model: String,
    first_ts: UnixSecs,
    last_ts: UnixSecs,
    counts: Counts,
    cost_usd: f64,
    unpriced_tokens: u64,
}

impl SessionAcc {
    fn new(first: &Record) -> Self {
        Self {
            service: first.service,
            session: first.session.clone(),
            project: first.project.clone(),
            model: first.model.clone(),
            first_ts: first.ts,
            last_ts: first.ts,
            counts: Counts::default(),
            cost_usd: 0.0,
            unpriced_tokens: 0,
        }
    }

    fn add(&mut self, record: &Record, cost: f64, unpriced: u64) {
        self.counts.add(&record.counts);
        self.cost_usd += cost;
        self.unpriced_tokens += unpriced;
        if record.ts >= self.last_ts {
            self.last_ts = record.ts;
            self.model = record.model.clone();
        }
        self.first_ts = self.first_ts.min(record.ts);
    }

    fn into_row(self) -> SessionRow {
        SessionRow {
            service: self.service,
            session: self.session,
            project: self.project,
            model: self.model,
            started: local_time(self.first_ts),
            counts: self.counts,
            cost_usd: self.cost_usd,
            unpriced_tokens: self.unpriced_tokens,
        }
    }
}

/// Local wall-clock time of a Unix timestamp in the system time zone.
fn local_datetime(ts: UnixSecs) -> Option<jiff::civil::DateTime> {
    let timestamp = jiff::Timestamp::from_second(ts).ok()?;
    Some(TimeZone::system().to_datetime(timestamp))
}

fn local_day(ts: UnixSecs) -> String {
    local_datetime(ts).map_or_else(|| "????-??-??".to_owned(), |dt| dt.date().to_string())
}

fn local_time(ts: UnixSecs) -> String {
    local_datetime(ts).map_or_else(
        || "-".to_owned(),
        |dt| dt.strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::Intent;

    fn rec(key: &str, model: &str, ts: UnixSecs, output: u64) -> Record {
        Record {
            service: ServiceId::Claude,
            key: key.to_owned(),
            ts,
            model: model.to_owned(),
            project: "p".to_owned(),
            session: "s".to_owned(),
            counts: Counts {
                input: 1,
                output,
                cache_read: 0,
                cache_write: 0,
            },
            turn: 0,
            intent: Intent::Other,
            tools: Vec::new(),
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

    fn all() -> Query {
        Query {
            since: None,
            service: None,
        }
    }

    #[test]
    fn duplicate_calls_count_once_and_filters_apply() {
        let records = vec![
            rec("a", "unknown-model", 1_000_000, 5),
            rec("a", "unknown-model", 1_000_000, 9),
            rec("b", "unknown-model", 2_000_000, 1),
        ];
        let all = build(&records, &all());
        assert_eq!(
            all.totals,
            Counts {
                input: 2,
                output: 10,
                cache_read: 0,
                cache_write: 0
            }
        );
        assert_eq!(all.session_count, 1);
        assert_eq!(all.unpriced_tokens, 12);
        assert_eq!(all.cost_usd, 0.0);

        let late = build(
            &records,
            &Query {
                since: Some(1_500_000),
                service: None,
            },
        );
        assert_eq!(late.totals.output, 1);

        let codex = build(
            &records,
            &Query {
                since: None,
                service: Some(ServiceId::Codex),
            },
        );
        assert_eq!(codex.totals.total(), 0);
        assert!(codex.sessions.is_empty());
    }

    #[test]
    fn activities_split_turns_and_count_one_shot() {
        let mut first = rec("a", "claude-sonnet-5-5", 1_000_000, 10);
        first.turn = 1;
        first.intent = Intent::Feature;
        first.tools = vec![tool("t1", "Edit", "a.rs", false)];
        let mut second = rec("b", "claude-sonnet-5-5", 1_000_100, 10);
        second.turn = 2;
        second.intent = Intent::Debugging;
        second.tools = vec![
            tool("t2", "Edit", "b.rs", false),
            tool("t3", "Bash", "cargo test", true),
        ];
        let records = vec![first, second];

        let report = build(&records, &all());
        let feature = report
            .activities
            .iter()
            .find(|r| r.activity == Activity::Feature)
            .unwrap();
        assert_eq!(
            (feature.turns, feature.edit_turns, feature.one_shot_turns),
            (1, 1, 1)
        );
        let debugging = report
            .activities
            .iter()
            .find(|r| r.activity == Activity::Debugging)
            .unwrap();
        assert_eq!((debugging.edit_turns, debugging.one_shot_turns), (1, 0));
        let sonnet = report
            .models
            .iter()
            .find(|m| m.name == "claude-sonnet-5-5")
            .unwrap();
        assert_eq!((sonnet.edit_turns, sonnet.one_shot_turns), (2, 1));
    }

    #[test]
    fn tool_calls_across_chunks_count_once_and_failures_merge() {
        // The same response logged as two chunks: the first carries the Bash call, the second
        // carries the failure of that call as well as a second call.
        let mut chunk1 = rec("m", "claude-sonnet-5-5", 1_000_000, 3);
        chunk1.tools = vec![tool("t1", "Bash", "cargo test", false)];
        let mut chunk2 = rec("m", "claude-sonnet-5-5", 1_000_000, 9);
        chunk2.tools = vec![
            tool("t1", "Bash", "cargo test", true),
            tool("t2", "Read", "a.rs", false),
        ];
        let report = build(&[chunk1, chunk2], &all());

        let bash = report.tools.iter().find(|t| t.name == "Bash").unwrap();
        assert_eq!((bash.calls, bash.failures), (1, 1));
        let read = report.tools.iter().find(|t| t.name == "Read").unwrap();
        assert_eq!(read.calls, 1);
        assert_eq!(report.shell_commands[0].name, "cargo");
    }

    #[test]
    fn mcp_servers_from_both_naming_forms() {
        let mut record = rec("a", "claude-sonnet-5-5", 1_000_000, 1);
        record.tools = vec![
            tool("1", "mcp__github__create_issue", "", false),
            tool("2", "mcp__github__list_prs", "", false),
            tool("3", "mcp__repl.js", "", false),
        ];
        let report = build(&[record], &all());
        assert_eq!(report.mcp_servers[0].name, "github");
        assert_eq!(report.mcp_servers[0].calls, 2);
        assert_eq!(report.mcp_servers[1].name, "repl");
    }

    #[test]
    fn hour_and_weekday_buckets_cover_all_tokens() {
        let records = vec![rec("a", "x", 1_000_000, 4), rec("b", "x", 1_200_000, 6)];
        let report = build(&records, &all());
        let by_hour: u64 = report.by_hour.iter().map(Counts::total).sum();
        let by_weekday: u64 = report.by_weekday.iter().map(Counts::total).sum();
        assert_eq!(by_hour, report.totals.total());
        assert_eq!(by_weekday, report.totals.total());
    }

    #[test]
    fn summarize_uses_half_open_range() {
        let records = vec![
            rec("a", "claude-sonnet-5-5", 1_000, 10),
            rec("b", "claude-sonnet-5-5", 2_000, 20),
        ];
        let summary = summarize(&records, None, Some(1_000), Some(2_000));
        assert_eq!(summary.counts.output, 10);
        assert!(summary.cost_usd > 0.0);
        assert_eq!(summary.unpriced_tokens, 0);
    }
}
