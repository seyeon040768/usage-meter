//! Turns records into the figures the settings tab shows. Pure functions, no I/O.

use std::collections::{BTreeMap, HashMap};

use jiff::tz::TimeZone;
use usage_meter_core::model::{ServiceId, UnixSecs};

use crate::pricing;
use crate::record::{Counts, Record, dedupe};

/// Session rows are capped so the table stays small.
pub const MAX_SESSION_ROWS: usize = 200;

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
}

#[derive(Clone, Debug, PartialEq)]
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

pub fn build(records: &[Record], query: &Query) -> Report {
    let filtered: Vec<&Record> = records
        .iter()
        .filter(|r| query.service.is_none_or(|s| s == r.service))
        .filter(|r| query.since.is_none_or(|since| r.ts >= since))
        .collect();
    let kept = dedupe(filtered);

    let mut report = Report::default();
    let mut daily: BTreeMap<String, Counts> = BTreeMap::new();
    let mut models: HashMap<String, GroupRow> = HashMap::new();
    let mut projects: HashMap<String, GroupRow> = HashMap::new();
    let mut sessions: HashMap<(ServiceId, String), SessionAcc> = HashMap::new();

    for record in kept {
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
        }
    }

    #[test]
    fn duplicate_calls_count_once_and_filters_apply() {
        let records = vec![
            rec("a", "unknown-model", 1_000_000, 5),
            rec("a", "unknown-model", 1_000_000, 9),
            rec("b", "unknown-model", 2_000_000, 1),
        ];
        let all = build(
            &records,
            &Query {
                since: None,
                service: None,
            },
        );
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
}
