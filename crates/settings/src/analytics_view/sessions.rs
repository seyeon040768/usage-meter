//! 세션: the most recent sessions, newest first.

use gpui_kit::*;
use usage_meter_analytics::aggregate::SessionRow;

use super::{AnalyticsView, format_tokens, header_row, note, section, table_row};

pub fn render(view: &AnalyticsView, cx: &App) -> Div {
    let rows: &[SessionRow] = &view.report.sessions;
    let mut list = div().flex().flex_col().gap_1().child(header_row(
        &[
            ("시작", false),
            ("서비스", false),
            ("프로젝트", true),
            ("모델", false),
            ("토큰", false),
            ("추정 비용", false),
        ],
        cx,
    ));
    if rows.is_empty() {
        list = list.child(note("기록 없음", cx));
    }
    for row in rows {
        list = list.child(table_row(
            vec![
                (row.started.clone(), false),
                (row.service.label().to_owned(), false),
                (row.project.clone(), true),
                (row.model.clone(), false),
                (format_tokens(row.counts.total()), false),
                (view.money.format(row.cost_usd, row.unpriced_tokens), false),
            ],
            cx,
        ));
    }
    section("세션 (최근순)", list, cx)
}
