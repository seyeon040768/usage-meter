//! Writes a `Report` to CSV or JSON. Costs are converted with the configured `Money`.
//! Pure string building; `write_file` is the only I/O.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::aggregate::{ActivityRow, DayRow, GroupRow, Report, SessionRow, ToolRow};
use crate::money::Money;
use crate::record::Counts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Json,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Json => "json",
        }
    }
}

/// Renders the whole report. Sections are separated by a blank line in CSV.
pub fn render(report: &Report, money: &Money, format: Format) -> String {
    match format {
        Format::Csv => to_csv(report, money),
        Format::Json => to_json(report, money),
    }
}

fn to_csv(report: &Report, money: &Money) -> String {
    let cur = &money.currency;
    let mut out = String::new();
    let mut line = |cells: &[String]| {
        let row: Vec<String> = cells.iter().map(|c| csv_cell(c)).collect();
        out.push_str(&row.join(","));
        out.push('\n');
    };

    let t = &report.totals;
    line(&["항목".into(), "값".into()]);
    line(&["총 토큰".into(), t.total().to_string()]);
    line(&["입력".into(), t.input.to_string()]);
    line(&["출력".into(), t.output.to_string()]);
    line(&["캐시 읽기".into(), t.cache_read.to_string()]);
    line(&["캐시 쓰기".into(), t.cache_write.to_string()]);
    line(&[
        format!("추정 비용 ({cur})"),
        money_cell(money, report.cost_usd),
    ]);
    line(&[
        "단가를 모르는 토큰".into(),
        report.unpriced_tokens.to_string(),
    ]);
    line(&["세션 수".into(), report.session_count.to_string()]);
    out.push('\n');

    section(
        &mut out,
        "일별",
        &["날짜", "총 토큰", "입력", "출력", "캐시 읽기", "캐시 쓰기"],
    );
    for DayRow { day, counts } in &report.daily {
        push_counts_row(&mut out, std::slice::from_ref(day), counts);
    }
    out.push('\n');

    group_section(&mut out, "모델별", &report.models, money);
    group_section(&mut out, "프로젝트별", &report.projects, money);

    section(
        &mut out,
        "활동별",
        &[
            "활동",
            "턴 수",
            "총 토큰",
            "추정 비용",
            "편집 턴",
            "한 번에 끝난 턴",
        ],
    );
    for row in &report.activities {
        activity_row(&mut out, row, money);
    }
    out.push('\n');

    tool_section(&mut out, "도구별", &report.tools);
    tool_section(&mut out, "MCP 서버별", &report.mcp_servers);
    tool_section(&mut out, "셸 명령별", &report.shell_commands);

    section(
        &mut out,
        "세션",
        &[
            "시작",
            "서비스",
            "프로젝트",
            "모델",
            "총 토큰",
            "추정 비용",
            "세션 ID",
        ],
    );
    for row in &report.sessions {
        session_row(&mut out, row, money);
    }
    out
}

fn section(out: &mut String, title: &str, header: &[&str]) {
    out.push_str(&csv_cell(title));
    out.push('\n');
    out.push_str(
        &header
            .iter()
            .map(|h| csv_cell(h))
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push('\n');
}

fn group_section(out: &mut String, title: &str, rows: &[GroupRow], money: &Money) {
    section(
        out,
        title,
        &[
            "이름",
            "총 토큰",
            "입력",
            "출력",
            "캐시 읽기",
            "캐시 쓰기",
            &format!("추정 비용 ({})", money.currency),
            "편집 턴",
            "한 번에 끝난 턴",
        ],
    );
    for row in rows {
        let mut cells = vec![row.name.clone()];
        cells.extend(counts_cells(&row.counts));
        cells.push(money_cell(money, row.cost_usd));
        cells.push(row.edit_turns.to_string());
        cells.push(row.one_shot_turns.to_string());
        push_row(out, &cells);
    }
    out.push('\n');
}

fn tool_section(out: &mut String, title: &str, rows: &[ToolRow]) {
    section(out, title, &["이름", "호출 수", "실패 수"]);
    for row in rows {
        push_row(
            out,
            &[
                row.name.clone(),
                row.calls.to_string(),
                row.failures.to_string(),
            ],
        );
    }
    out.push('\n');
}

fn activity_row(out: &mut String, row: &ActivityRow, money: &Money) {
    push_row(
        out,
        &[
            format!("{:?}", row.activity),
            row.turns.to_string(),
            row.counts.total().to_string(),
            money_cell(money, row.cost_usd),
            row.edit_turns.to_string(),
            row.one_shot_turns.to_string(),
        ],
    );
}

fn session_row(out: &mut String, row: &SessionRow, money: &Money) {
    push_row(
        out,
        &[
            row.started.clone(),
            row.service.label().to_owned(),
            row.project.clone(),
            row.model.clone(),
            row.counts.total().to_string(),
            money_cell(money, row.cost_usd),
            row.session.clone(),
        ],
    );
}

fn push_counts_row(out: &mut String, lead: &[String], counts: &Counts) {
    let mut cells = lead.to_vec();
    cells.extend(counts_cells(counts));
    push_row(out, &cells);
}

fn counts_cells(counts: &Counts) -> Vec<String> {
    vec![
        counts.total().to_string(),
        counts.input.to_string(),
        counts.output.to_string(),
        counts.cache_read.to_string(),
        counts.cache_write.to_string(),
    ]
}

fn push_row(out: &mut String, cells: &[String]) {
    let row: Vec<String> = cells.iter().map(|c| csv_cell(c)).collect();
    out.push_str(&row.join(","));
    out.push('\n');
}

/// Costs are written as plain numbers in the chosen currency, so spreadsheets can sum them.
fn money_cell(money: &Money, usd: f64) -> String {
    format!("{:.4}", money.convert(usd))
}

/// Quotes a cell when it holds a comma, quote or line break. Text that starts with a character a
/// spreadsheet would read as a formula gets a leading apostrophe, so opening the file cannot run
/// anything. Numbers never start with these characters, so they are not affected.
pub fn csv_cell(value: &str) -> String {
    let guarded = if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

#[derive(Serialize)]
struct JsonReport<'a> {
    currency: &'a str,
    usd_rate: f64,
    totals: &'a Counts,
    cost: f64,
    unpriced_tokens: u64,
    session_count: usize,
    daily: &'a [DayRow],
    models: Vec<JsonGroup<'a>>,
    projects: Vec<JsonGroup<'a>>,
    activities: Vec<JsonActivity<'a>>,
    tools: &'a [ToolRow],
    mcp_servers: &'a [ToolRow],
    shell_commands: &'a [ToolRow],
    sessions: Vec<JsonSession<'a>>,
    by_hour: &'a [Counts; 24],
    by_weekday: &'a [Counts; 7],
}

#[derive(Serialize)]
struct JsonGroup<'a> {
    name: &'a str,
    counts: &'a Counts,
    cost: f64,
    unpriced_tokens: u64,
    edit_turns: usize,
    one_shot_turns: usize,
}

#[derive(Serialize)]
struct JsonActivity<'a> {
    activity: String,
    turns: usize,
    counts: &'a Counts,
    cost: f64,
    unpriced_tokens: u64,
    edit_turns: usize,
    one_shot_turns: usize,
}

#[derive(Serialize)]
struct JsonSession<'a> {
    service: &'static str,
    session: &'a str,
    project: &'a str,
    model: &'a str,
    started: &'a str,
    counts: &'a Counts,
    cost: f64,
    unpriced_tokens: u64,
}

fn json_groups<'a>(rows: &'a [GroupRow], money: &Money) -> Vec<JsonGroup<'a>> {
    rows.iter()
        .map(|g| JsonGroup {
            name: &g.name,
            counts: &g.counts,
            cost: money.convert(g.cost_usd),
            unpriced_tokens: g.unpriced_tokens,
            edit_turns: g.edit_turns,
            one_shot_turns: g.one_shot_turns,
        })
        .collect()
}

fn to_json(report: &Report, money: &Money) -> String {
    let convert = |usd: f64| money.convert(usd);
    let doc = JsonReport {
        currency: &money.currency,
        usd_rate: money.usd_rate,
        totals: &report.totals,
        cost: convert(report.cost_usd),
        unpriced_tokens: report.unpriced_tokens,
        session_count: report.session_count,
        daily: &report.daily,
        models: json_groups(&report.models, money),
        projects: json_groups(&report.projects, money),
        activities: report
            .activities
            .iter()
            .map(|a| JsonActivity {
                activity: format!("{:?}", a.activity),
                turns: a.turns,
                counts: &a.counts,
                cost: convert(a.cost_usd),
                unpriced_tokens: a.unpriced_tokens,
                edit_turns: a.edit_turns,
                one_shot_turns: a.one_shot_turns,
            })
            .collect(),
        tools: &report.tools,
        mcp_servers: &report.mcp_servers,
        shell_commands: &report.shell_commands,
        sessions: report
            .sessions
            .iter()
            .map(|s| JsonSession {
                service: s.service.label(),
                session: &s.session,
                project: &s.project,
                model: &s.model,
                started: &s.started,
                counts: &s.counts,
                cost: convert(s.cost_usd),
                unpriced_tokens: s.unpriced_tokens,
            })
            .collect(),
        by_hour: &report.by_hour,
        by_weekday: &report.by_weekday,
    };
    serde_json::to_string_pretty(&doc).unwrap_or_else(|_| "{}".to_owned())
}

/// `usage-meter-<period>-<YYYYMMDD-HHMMSS>.<ext>`. `period` is a label such as `30d` or `all`.
pub fn file_name(period: &str, stamp: &str, format: Format) -> String {
    format!("usage-meter-{period}-{stamp}.{}", format.extension())
}

/// Writes `contents` to `dir/name`, creating `dir` if needed. Returns the full path.
pub fn write_file(dir: &Path, name: &str, contents: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    std::fs::write(&path, contents)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aggregate::{Query, build};
    use crate::classify::Intent;
    use crate::record::{Record, ToolUse};
    use usage_meter_core::model::ServiceId;

    #[test]
    fn csv_quotes_and_guards_cells() {
        assert_eq!(csv_cell("plain"), "plain");
        assert_eq!(csv_cell("a,b"), "\"a,b\"");
        assert_eq!(csv_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(csv_cell("=SUM(A1)"), "'=SUM(A1)");
        assert_eq!(csv_cell("-1"), "'-1");
    }

    fn sample_report() -> Report {
        let record = Record {
            service: ServiceId::Claude,
            key: "m1".into(),
            ts: 1_000_000,
            model: "claude-sonnet-5-5".into(),
            project: "C:\\work, with comma".into(),
            session: "abcdef12-3456".into(),
            counts: Counts {
                input: 1_000_000,
                output: 0,
                cache_read: 0,
                cache_write: 0,
            },
            turn: 1,
            intent: Intent::Feature,
            tools: vec![ToolUse {
                id: "t1".into(),
                name: "Edit".into(),
                detail: "a.rs".into(),
                failed: false,
            }],
        };
        build(
            &[record],
            &Query {
                since: None,
                service: None,
            },
        )
    }

    #[test]
    fn csv_has_sections_and_converted_costs() {
        let money = Money {
            currency: "KRW".into(),
            usd_rate: 1_000.0,
        };
        let csv = render(&sample_report(), &money, Format::Csv);
        assert!(csv.starts_with("항목,값\n"));
        // $2.00 for 1M input tokens at Sonnet 5.5, converted at 1,000 KRW per USD.
        assert!(csv.contains("추정 비용 (KRW),2000.0000"), "{csv}");
        assert!(csv.contains("\"C:\\work, with comma\""), "{csv}");
        assert!(csv.contains("\n\n모델별\n"), "{csv}");
        assert!(csv.contains("\n활동별\n"), "{csv}");
    }

    #[test]
    fn json_parses_and_carries_currency() {
        let money = Money {
            currency: "USD".into(),
            usd_rate: 1.0,
        };
        let json = render(&sample_report(), &money, Format::Json);
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid json");
        assert_eq!(value["currency"], "USD");
        assert_eq!(value["sessions"][0]["service"], "Claude");
        assert_eq!(value["activities"][0]["activity"], "Feature");
    }

    #[test]
    fn file_name_has_period_stamp_and_extension() {
        assert_eq!(
            file_name("30d", "20261213-101500", Format::Csv),
            "usage-meter-30d-20261213-101500.csv"
        );
    }
}
