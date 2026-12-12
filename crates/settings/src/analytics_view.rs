//! The "사용량 분석" tab. Scanning starts the first time the tab is shown and only then; there is
//! no timer or file watcher, and "새로고침" is the only way to scan again.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    chart::BarChart,
    scroll::ScrollableElement as _,
};
use gpui_kit::*;
use usage_meter_analytics::aggregate::{DayRow, GroupRow, Report, SessionRow};
use usage_meter_analytics::{Query, Record, Sources, build, scan};
use usage_meter_core::model::{ServiceId, now_unix};

const DAY_SECS: i64 = 86_400;
const MODEL_ROWS: usize = 12;
const PROJECT_ROWS: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Period {
    Days(i64),
    All,
}

impl Period {
    const ALL: [(Period, &'static str); 4] = [
        (Period::Days(7), "7일"),
        (Period::Days(30), "30일"),
        (Period::Days(90), "90일"),
        (Period::All, "전체"),
    ];

    fn since(self, now: i64) -> Option<i64> {
        match self {
            Period::Days(days) => Some(now - days * DAY_SECS),
            Period::All => None,
        }
    }
}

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
    report: Report,
    _task: Option<Task<()>>,
}

impl AnalyticsView {
    pub fn new() -> Self {
        Self {
            status: Status::NotScanned,
            period: Period::Days(30),
            service: ServiceFilter::All,
            report: Report::default(),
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
        self.status = Status::Scanning;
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
        self.report = match &self.status {
            Status::Done(loaded) => build(
                &loaded.records,
                &Query {
                    since: self.period.since(now_unix()),
                    service: match self.service {
                        ServiceFilter::All => None,
                        ServiceFilter::Only(id) => Some(id),
                    },
                },
            ),
            _ => Report::default(),
        };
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

    fn header(&self, cx: &mut Context<Self>) -> Div {
        let scanning = matches!(self.status, Status::Scanning);
        let mut periods = div().flex().gap_1();
        for (index, (period, label)) in Period::ALL.into_iter().enumerate() {
            let selected = self.period == period;
            let button = Button::new(("period", index)).small().label(label);
            periods = periods.child(
                if selected {
                    button.primary()
                } else {
                    button.ghost()
                }
                .on_click(cx.listener(move |this, _, _, cx| this.set_period(period, cx))),
            );
        }
        let mut services = div().flex().gap_1();
        for (index, (service, label)) in ServiceFilter::ALL.into_iter().enumerate() {
            let selected = self.service == service;
            let button = Button::new(("service", index)).small().label(label);
            services = services.child(
                if selected {
                    button.primary()
                } else {
                    button.ghost()
                }
                .on_click(cx.listener(move |this, _, _, cx| this.set_service(service, cx))),
            );
        }
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(periods)
            .child(services)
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
            )
    }

    fn status_line(&self, cx: &App) -> Div {
        let muted = cx.theme().muted_foreground;
        let text: SharedString = match &self.status {
            Status::NotScanned => "탭을 열면 로그를 분석합니다.".into(),
            Status::Scanning => "로그를 분석하는 중입니다…".into(),
            Status::Failed(message) => format!("분석 실패: {message}").into(),
            Status::Done(loaded) => format!(
                "파일 {}개 (이번에 다시 읽음 {}개) · 해석하지 못한 줄 {}개 · API 단가 기준 추정치",
                loaded.files, loaded.reparsed, loaded.skipped
            )
            .into(),
        };
        div().text_xs().text_color(muted).child(text)
    }

    fn summary(&self, cx: &App) -> Div {
        let report = &self.report;
        let totals = &report.totals;
        let tiles = [
            ("총 토큰", format_tokens(totals.total())),
            ("입력", format_tokens(totals.input)),
            ("출력", format_tokens(totals.output)),
            ("캐시 읽기", format_tokens(totals.cache_read)),
            ("캐시 쓰기", format_tokens(totals.cache_write)),
            (
                "추정 비용",
                format_usd(report.cost_usd, report.unpriced_tokens),
            ),
            ("세션", report.session_count.to_string()),
        ];
        let mut grid = div().flex().flex_wrap().gap_3();
        for (label, value) in tiles {
            grid = grid.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w(px(104.))
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value),
                    ),
            );
        }
        grid
    }

    fn daily_chart(&self, cx: &App) -> Div {
        let caption = div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child("일별 토큰");
        let body = if self.report.daily.is_empty() {
            empty_note("표시할 사용 기록이 없습니다.", cx)
        } else {
            div().h(px(180.)).child(
                BarChart::new(self.report.daily.clone())
                    .band(|row: &DayRow| short_day(&row.day))
                    .value(|row: &DayRow| row.counts.total() as f64),
            )
        };
        div().flex().flex_col().gap_2().child(caption).child(body)
    }

    fn groups(&self, title: &'static str, rows: &[GroupRow], limit: usize, cx: &App) -> Div {
        let mut list = div().flex().flex_col().gap_1();
        if rows.is_empty() {
            list = list.child(empty_note("기록 없음", cx));
        }
        for row in rows.iter().take(limit) {
            list = list.child(table_row(
                vec![
                    (row.name.clone(), true),
                    (format_tokens(row.counts.total()), false),
                    (format_usd(row.cost_usd, row.unpriced_tokens), false),
                ],
                cx,
            ));
        }
        section(title, list, cx)
    }

    fn sessions(&self, cx: &App) -> Div {
        let rows: &[SessionRow] = &self.report.sessions;
        let mut list = div().flex().flex_col().gap_1();
        if rows.is_empty() {
            list = list.child(empty_note("기록 없음", cx));
        }
        for row in rows {
            list = list.child(table_row(
                vec![
                    (row.started.clone(), false),
                    (row.service.label().to_owned(), false),
                    (row.project.clone(), true),
                    (row.model.clone(), true),
                    (format_tokens(row.counts.total()), false),
                    (format_usd(row.cost_usd, row.unpriced_tokens), false),
                ],
                cx,
            ));
        }
        section("세션 (최근순)", list, cx)
    }

    fn body(&self, cx: &App) -> Div {
        match &self.status {
            Status::Done(_) => div()
                .flex()
                .flex_col()
                .gap_5()
                .child(self.summary(cx))
                .child(self.daily_chart(cx))
                .child(self.groups("모델별", &self.report.models, MODEL_ROWS, cx))
                .child(self.groups("프로젝트별", &self.report.projects, PROJECT_ROWS, cx))
                .child(self.sessions(cx)),
            _ => div().child(empty_note("", cx)),
        }
    }

    fn render_analytics(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let footnote = div()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .child(
                "Claude Code와 Codex의 로컬 세션 로그만 읽습니다. 구독 청구액이 아니라 API 단가로 환산한 추정치입니다. 캐시 쓰기 단가는 입력가의 1.25배로 가정했고, 단가를 알 수 없는 토큰은 비용에서 빠집니다(+미확인). Antigravity(agy)는 로그 형식이 달라 제외했습니다.",
            );
        let content = div()
            .flex()
            .flex_col()
            .gap_4()
            .p_4()
            .child(self.header(cx))
            .child(self.status_line(cx))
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

fn empty_note(text: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// One table row. The first column takes the remaining width; the others are fixed.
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
            div()
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(text)
        });
    }
    row
}

/// `1234567` -> `1.23M`, `45678` -> `45.7K`.
pub fn format_tokens(tokens: u64) -> String {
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

/// Estimated cost. Tokens without a known price are reported in the cell as a count instead of
/// being silently counted as free.
fn format_usd(cost: f64, unpriced_tokens: u64) -> String {
    match (cost > 0.0, unpriced_tokens > 0) {
        (false, true) => "단가 없음".to_owned(),
        (false, false) => "$0".to_owned(),
        (true, true) => format!("${cost:.2} +미확인"),
        (true, false) => format!("${cost:.2}"),
    }
}

/// `2026-12-09` -> `12-09`.
fn short_day(day: &str) -> String {
    day.get(5..).unwrap_or(day).to_owned()
}
