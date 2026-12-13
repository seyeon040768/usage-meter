//! The "사용량 분석" tab. Scanning starts the first time the tab is shown and only then; there is
//! no timer or file watcher, and "새로고침" is the only way to scan again. The state lives here;
//! each section is a submodule that renders from it.

mod activity;
mod findings;
mod models;
mod overview;
mod sessions;
mod tools;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
    tab::TabBar,
};
use gpui_kit::*;
use usage_meter_analytics::Counts;
use usage_meter_analytics::aggregate::{Report, Summary, build, summarize};
use usage_meter_analytics::export::{self, Format};
use usage_meter_analytics::money::Money;
use usage_meter_analytics::optimize::{Finding, analyze};
use usage_meter_analytics::period::{Period, previous_window, stamp_now};
use usage_meter_analytics::{Query, Record, Sources, scan};
use usage_meter_core::config;
use usage_meter_core::model::{ServiceId, now_unix};

const DEFAULT_PERIOD: Period = Period::Days(30);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ServiceFilter {
    All,
    Only(ServiceId),
}

impl ServiceFilter {
    const ALL: [(ServiceFilter, &'static str); 3] = [
        (ServiceFilter::All, "전체"),
        (ServiceFilter::Only(ServiceId::Claude), "Claude"),
        (ServiceFilter::Only(ServiceId::Codex), "Codex"),
    ];

    fn service(self) -> Option<ServiceId> {
        match self {
            ServiceFilter::All => None,
            ServiceFilter::Only(id) => Some(id),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Overview,
    Activity,
    Tools,
    Models,
    Findings,
    Sessions,
}

impl Section {
    const ALL: [(Section, &'static str); 6] = [
        (Section::Overview, "개요"),
        (Section::Activity, "활동"),
        (Section::Tools, "도구"),
        (Section::Models, "모델"),
        (Section::Findings, "절감 제안"),
        (Section::Sessions, "세션"),
    ];
}

/// What one scan read. Kept so that changing the filters does not read the logs again.
struct Loaded {
    records: Vec<Record>,
    files: usize,
    reparsed: usize,
    skipped: u32,
}

enum Status {
    NotScanned,
    Scanning,
    Failed(SharedString),
    Done(Loaded),
}

pub struct AnalyticsView {
    status: Status,
    period: Period,
    service: ServiceFilter,
    section: Section,
    money: Money,
    report: Report,
    /// Totals of the comparison window. `None` when the period has no start.
    previous: Option<Summary>,
    findings: Vec<Finding>,
    export_notice: Option<SharedString>,
    _task: Option<Task<()>>,
}

impl AnalyticsView {
    pub fn new() -> Self {
        Self {
            status: Status::NotScanned,
            period: DEFAULT_PERIOD,
            service: ServiceFilter::All,
            section: Section::Overview,
            money: load_money(),
            report: Report::default(),
            previous: None,
            findings: Vec::new(),
            export_notice: None,
            _task: None,
        }
    }

    /// Called when the tab is shown. Scans once; later calls do nothing.
    pub fn ensure_scanned(&mut self, cx: &mut Context<Self>) {
        if matches!(self.status, Status::NotScanned) {
            self.start_scan(cx);
        }
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        // Re-read the currency so that a change in the settings takes effect on the next scan.
        self.money = load_money();
        self.status = Status::Scanning;
        self.export_notice = None;
        cx.notify();
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { load_logs() })
                .await;
            // The window may have closed while scanning; then there is nothing to update.
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(loaded) => Status::Done(loaded),
                    Err(message) => Status::Failed(message.into()),
                };
                this.refresh_report();
                cx.notify();
            });
        }));
    }

    fn refresh_report(&mut self) {
        let Status::Done(loaded) = &self.status else {
            self.report = Report::default();
            self.previous = None;
            self.findings.clear();
            return;
        };
        let now = now_unix();
        let since = self.period.since(now);
        let service = self.service.service();
        self.report = build(&loaded.records, &Query { since, service });
        self.previous = since.map(|since| {
            let (start, end) = previous_window(since, now);
            summarize(&loaded.records, service, Some(start), Some(end))
        });
        let in_scope = loaded.records.iter().filter(|record| {
            service.is_none_or(|s| s == record.service) && since.is_none_or(|s| record.ts >= s)
        });
        self.findings = analyze(in_scope);
    }

    fn set_period(&mut self, period: Period, cx: &mut Context<Self>) {
        self.period = period;
        self.refresh_report();
        cx.notify();
    }

    fn set_service(&mut self, service: ServiceFilter, cx: &mut Context<Self>) {
        self.service = service;
        self.refresh_report();
        cx.notify();
    }

    fn set_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        cx.notify();
    }

    /// Writes the current report to the Downloads folder and reports the path or the error.
    fn export(&mut self, format: Format, cx: &mut Context<Self>) {
        let text = export::render(&self.report, &self.money, format);
        let name = export::file_name(&self.period.file_label(), &stamp_now(), format);
        let dir = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        self.export_notice = Some(match export::write_file(&dir, &name, &text) {
            Ok(path) => format!("저장함: {}", path.display()).into(),
            Err(error) => format!("저장하지 못했습니다: {error}").into(),
        });
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let scanning = matches!(self.status, Status::Scanning);
        let done = matches!(self.status, Status::Done(_));
        let entity = cx.entity().downgrade();

        let period_index = Period::PRESETS
            .iter()
            .position(|(period, _)| *period == self.period)
            .unwrap_or(0);
        let period_bar = TabBar::new("analytics-period")
            .segmented()
            .small()
            .children(Period::PRESETS.iter().map(|(_, label)| *label))
            .selected_index(period_index)
            .on_click({
                let entity = entity.clone();
                move |index, _, cx| {
                    let period = Period::PRESETS[*index].0;
                    entity
                        .update(cx, |this, cx| this.set_period(period, cx))
                        .ok();
                }
            });

        let service_index = ServiceFilter::ALL
            .iter()
            .position(|(filter, _)| *filter == self.service)
            .unwrap_or(0);
        let service_bar = TabBar::new("analytics-service")
            .segmented()
            .small()
            .children(ServiceFilter::ALL.iter().map(|(_, label)| *label))
            .selected_index(service_index)
            .on_click({
                let entity = entity.clone();
                move |index, _, cx| {
                    let filter = ServiceFilter::ALL[*index].0;
                    entity
                        .update(cx, |this, cx| this.set_service(filter, cx))
                        .ok();
                }
            });

        let actions = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new("export-csv")
                    .small()
                    .outline()
                    .label("CSV 내보내기")
                    .disabled(!done)
                    .on_click(cx.listener(|this, _, _, cx| this.export(Format::Csv, cx))),
            )
            .child(
                Button::new("export-json")
                    .small()
                    .outline()
                    .label("JSON 내보내기")
                    .disabled(!done)
                    .on_click(cx.listener(|this, _, _, cx| this.export(Format::Json, cx))),
            )
            .child(
                Button::new("rescan")
                    .small()
                    .ghost()
                    .label(if scanning {
                        "분석 중…"
                    } else {
                        "새로고침"
                    })
                    .disabled(scanning)
                    .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
            );

        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_3()
                    .child(period_bar)
                    .child(service_bar),
            )
            .child(actions)
    }

    fn status_line(&self, cx: &App) -> Div {
        let muted = cx.theme().muted_foreground;
        let text: SharedString = match &self.status {
            Status::NotScanned => "탭을 열면 로그를 분석합니다.".into(),
            Status::Scanning => "로그를 분석하는 중입니다…".into(),
            Status::Failed(message) => format!("분석 실패: {message}").into(),
            Status::Done(loaded) => format!(
                "파일 {}개 (이번에 다시 읽음 {}개) · 세션 {}개 · 해석하지 못한 줄 {}개 · 통화 {} (1 USD = {})",
                loaded.files,
                loaded.reparsed,
                self.report.session_count,
                loaded.skipped,
                self.money.currency,
                self.money.usd_rate
            )
            .into(),
        };
        let mut line = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .text_xs()
            .text_color(muted)
            .child(text);
        if let Some(notice) = &self.export_notice {
            line = line.child(
                div()
                    .text_color(cx.theme().foreground)
                    .child(notice.clone()),
            );
        }
        line
    }

    fn section_bar(&self, cx: &mut Context<Self>) -> TabBar {
        let entity = cx.entity().downgrade();
        let index = Section::ALL
            .iter()
            .position(|(section, _)| *section == self.section)
            .unwrap_or(0);
        TabBar::new("analytics-section")
            .underline()
            .small()
            .children(Section::ALL.iter().map(|(_, label)| *label))
            .selected_index(index)
            .on_click(move |index, _, cx| {
                let section = Section::ALL[*index].0;
                entity
                    .update(cx, |this, cx| this.set_section(section, cx))
                    .ok();
            })
    }

    fn body(&self, cx: &App) -> Div {
        match &self.status {
            Status::NotScanned => note("탭을 열면 로그를 분석합니다.", cx),
            Status::Scanning => note("로그를 분석하는 중입니다…", cx),
            Status::Failed(message) => note(format!("분석 실패: {message}"), cx),
            Status::Done(_) => match self.section {
                Section::Overview => overview::render(self, cx),
                Section::Activity => activity::render(self, cx),
                Section::Tools => tools::render(self, cx),
                Section::Models => models::render(self, cx),
                Section::Findings => findings::render(self, cx),
                Section::Sessions => sessions::render(self, cx),
            },
        }
    }

    fn render_analytics(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let footnote = note(
            "Claude Code와 Codex의 로컬 세션 로그만 읽습니다. 구독 청구액이 아니라 API 단가로 환산한 추정치입니다. 단가를 알 수 없는 토큰은 비용에서 빠지며, 그런 토큰이 있으면 '일부 미확인'으로 표시됩니다. 통화와 환율은 설정 파일의 [analytics] 항목에서 정합니다. Antigravity(agy)는 로그 형식이 달라 제외했습니다.",
            cx,
        );
        let section_bar = self.section_bar(cx);
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(self.header(cx))
            .child(self.status_line(cx))
            .child(section_bar)
            .child(self.body(cx))
            .child(footnote);
        div()
            .flex_1()
            .min_h_0()
            .child(div().size_full().overflow_y_scrollbar().child(content))
    }
}

impl Render for AnalyticsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_analytics(cx)
    }
}

/// Reads the currency and rate from the config file. A missing or broken file gives the defaults.
fn load_money() -> Money {
    let analytics = config::load_or_create().analytics;
    Money {
        currency: analytics.currency,
        usd_rate: analytics.usd_rate,
    }
}

/// Reads and parses the logs. Runs on a background thread.
fn load_logs() -> Result<Loaded, String> {
    let sources = Sources::default_locations().ok_or("홈 폴더를 찾을 수 없습니다")?;
    let cache = usage_meter_analytics::default_cache_path();
    let scanned = scan(&sources, &cache).map_err(|err| format!("{err:#}"))?;
    Ok(Loaded {
        records: scanned.records,
        files: scanned.files,
        reparsed: scanned.reparsed,
        skipped: scanned.skipped,
    })
}

/// Shared by the sections: a titled block with its body below the title.
fn section(title: &'static str, body: Div, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().foreground)
                .child(title),
        )
        .child(body)
}

/// A muted line of text: empty states, help and footnotes.
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// Column titles above a table. Same geometry as `table_row`.
fn header_row(cells: &[(&str, bool)], cx: &App) -> Div {
    let cells = cells
        .iter()
        .map(|(text, grow)| (text.to_string(), *grow))
        .collect();
    table_row(cells, cx)
        .py_0()
        .border_b_0()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
}

/// One table row. The cells marked `true` take the remaining width; the others are fixed.
fn table_row(cells: Vec<(String, bool)>, cx: &App) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap_3()
        .px_2()
        .py_1()
        .text_sm()
        .border_b_1()
        .border_color(cx.theme().border);
    for (text, grow) in cells {
        row = row.child(if grow {
            div().flex_1().min_w_0().truncate().child(text)
        } else {
            div().flex_shrink_0().child(text)
        });
    }
    row
}

/// `1234567` -> `1.23M`, `45678` -> `45.7K`.
fn format_tokens(tokens: u64) -> String {
    let value = tokens as f64;
    if value >= 1e9 {
        format!("{:.2}B", value / 1e9)
    } else if value >= 1e6 {
        format!("{:.2}M", value / 1e6)
    } else if value >= 1e3 {
        format!("{:.1}K", value / 1e3)
    } else {
        tokens.to_string()
    }
}

/// `2026-12-09` -> `12-09`.
fn short_day(day: &str) -> String {
    day.get(5..).unwrap_or(day).to_owned()
}

/// Share of the input-side tokens that were cache reads. `—` when there was no input.
fn cache_share(counts: &Counts) -> String {
    let input_side = counts.input + counts.cache_read + counts.cache_write;
    if input_side == 0 {
        "—".to_owned()
    } else {
        format!(
            "{:.0}%",
            counts.cache_read as f64 / input_side as f64 * 100.0
        )
    }
}

/// "5 of 8 turns finished in one go", or `—` when no turn edited files.
fn one_shot_share(one_shot: usize, edits: usize) -> String {
    if edits == 0 {
        "—".to_owned()
    } else {
        format!(
            "{:.0}% ({one_shot}/{edits})",
            one_shot as f64 / edits as f64 * 100.0
        )
    }
}

/// Change against the previous period, e.g. `직전 기간 대비 +20%`. `None` when there is no base.
/// Change against the previous period. A near-empty previous period would print a figure like
/// `+49183%`, so anything at 10x or more says so in words instead.
fn change_text(current: f64, previous: f64) -> Option<String> {
    if previous <= 0.0 {
        return None;
    }
    let ratio = current / previous;
    if ratio >= 10.0 {
        return Some("직전 기간 대비 10배 이상".to_owned());
    }
    Some(format!("직전 기간 대비 {:+.0}%", (ratio - 1.0) * 100.0))
}

#[cfg(test)]
mod tests {
    // `gpui_kit::*` exports its own `test` attribute, so the standard one is named in full.
    use super::{cache_share, change_text, format_tokens, one_shot_share};
    use usage_meter_analytics::Counts;

    #[core::prelude::v1::test]
    fn tokens_use_compact_units() {
        assert_eq!(format_tokens(1_234_567), "1.23M");
        assert_eq!(format_tokens(45_678), "45.7K");
        assert_eq!(format_tokens(999), "999");
    }

    #[core::prelude::v1::test]
    fn change_needs_a_base() {
        assert_eq!(
            change_text(120.0, 100.0).as_deref(),
            Some("직전 기간 대비 +20%")
        );
        assert_eq!(change_text(5.0, 0.0), None);
        assert_eq!(
            change_text(500.0, 1.0).as_deref(),
            Some("직전 기간 대비 10배 이상")
        );
        assert_eq!(
            change_text(50.0, 100.0).as_deref(),
            Some("직전 기간 대비 -50%")
        );
    }

    #[core::prelude::v1::test]
    fn shares_show_dash_without_base() {
        assert_eq!(one_shot_share(0, 0), "—");
        assert_eq!(one_shot_share(3, 4), "75% (3/4)");
        assert_eq!(cache_share(&Counts::default()), "—");
    }
}
