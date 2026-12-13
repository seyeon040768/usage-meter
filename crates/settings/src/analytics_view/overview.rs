//! 개요: totals against the previous period, the daily trend, the time-of-day and weekday shape,
//! and the projects that used the most tokens.

use gpui_kit::component::{ActiveTheme as _, chart::BarChart};
use gpui_kit::*;
use usage_meter_analytics::aggregate::DayRow;

use super::{
    AnalyticsView, change_text, format_tokens, header_row, note, section, short_day, table_row,
};

const PROJECT_ROWS: usize = 12;
const WEEKDAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];

/// One bar of a small distribution chart.
#[derive(Clone)]
struct Bucket {
    label: String,
    tokens: f64,
}

pub fn render(view: &AnalyticsView, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(tiles(view, cx))
        .child(daily(view, cx))
        .child(distribution(view, cx))
        .child(projects(view, cx))
}

fn tiles(view: &AnalyticsView, cx: &App) -> Div {
    let report = &view.report;
    let totals = &report.totals;
    let previous = view.previous.as_ref();
    let tokens = totals.total() as f64;
    let items = [
        tile(
            "총 토큰",
            format_tokens(totals.total()),
            previous.and_then(|p| change_text(tokens, p.counts.total() as f64)),
            cx,
        ),
        tile("입력", format_tokens(totals.input), None, cx),
        tile("출력", format_tokens(totals.output), None, cx),
        tile("캐시 읽기", format_tokens(totals.cache_read), None, cx),
        tile("캐시 쓰기", format_tokens(totals.cache_write), None, cx),
        tile(
            "추정 비용",
            view.money.format(report.cost_usd, report.unpriced_tokens),
            previous.and_then(|p| change_text(report.cost_usd, p.cost_usd)),
            cx,
        ),
    ];
    let mut grid = div().flex().flex_wrap().gap_3();
    for item in items {
        grid = grid.child(item);
    }
    grid
}

fn tile(label: &'static str, value: String, change: Option<String>, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let mut body = div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w(px(104.))
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .child(div().text_xs().text_color(muted).child(label))
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        );
    if let Some(change) = change {
        body = body.child(div().text_xs().text_color(muted).child(change));
    }
    body
}

fn daily(view: &AnalyticsView, cx: &App) -> Div {
    let rows: &[DayRow] = &view.report.daily;
    let body = if rows.is_empty() {
        note("표시할 사용 기록이 없습니다. 기간을 넓혀 보세요.", cx)
    } else {
        div().h(px(180.)).child(
            BarChart::new(rows.to_vec())
                .band(|row: &DayRow| short_day(&row.day))
                .value(|row: &DayRow| row.counts.total() as f64)
                .value_axis(true)
                .value_tick_format(|tick: f64| format_tokens(tick.max(0.0) as u64)),
        )
    };
    section("일별 토큰", body, cx)
}

fn distribution(view: &AnalyticsView, cx: &App) -> Div {
    let report = &view.report;
    let hours: Vec<Bucket> = report
        .by_hour
        .iter()
        .enumerate()
        .map(|(hour, counts)| Bucket {
            // Every third hour is labelled so the 24 bars stay readable.
            label: if hour % 3 == 0 {
                hour.to_string()
            } else {
                String::new()
            },
            tokens: counts.total() as f64,
        })
        .collect();
    let weekdays: Vec<Bucket> = WEEKDAYS
        .iter()
        .zip(report.by_weekday.iter())
        .map(|(day, counts)| Bucket {
            label: day.to_string(),
            tokens: counts.total() as f64,
        })
        .collect();
    div()
        .flex()
        .flex_wrap()
        .gap_6()
        .child(div().flex_1().min_w(px(260.)).child(bucket_chart(
            "시간대별 토큰 (로컬 시간)",
            hours,
            cx,
        )))
        .child(
            div()
                .flex_1()
                .min_w(px(200.))
                .child(bucket_chart("요일별 토큰", weekdays, cx)),
        )
}

fn bucket_chart(title: &'static str, buckets: Vec<Bucket>, cx: &App) -> Div {
    let empty = buckets.iter().all(|bucket| bucket.tokens == 0.0);
    let body = if empty {
        note("기록 없음", cx)
    } else {
        div().h(px(140.)).child(
            BarChart::new(buckets)
                .band(|bucket: &Bucket| bucket.label.clone())
                .value(|bucket: &Bucket| bucket.tokens)
                .value_axis(true)
                .value_tick_format(|tick: f64| format_tokens(tick.max(0.0) as u64)),
        )
    };
    section(title, body, cx)
}

fn projects(view: &AnalyticsView, cx: &App) -> Div {
    let rows = &view.report.projects;
    let mut list = div().flex().flex_col().gap_1().child(header_row(
        &[("프로젝트", true), ("토큰", false), ("추정 비용", false)],
        cx,
    ));
    if rows.is_empty() {
        list = list.child(note("기록 없음", cx));
    }
    for row in rows.iter().take(PROJECT_ROWS) {
        list = list.child(table_row(
            vec![
                (row.name.clone(), true),
                (format_tokens(row.counts.total()), false),
                (view.money.format(row.cost_usd, row.unpriced_tokens), false),
            ],
            cx,
        ));
    }
    section("프로젝트별", list, cx)
}
