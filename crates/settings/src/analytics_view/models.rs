//! 모델: the models side by side, with cost, cache hit rate and one-shot share.

use gpui_kit::*;

use super::{
    AnalyticsView, cache_share, format_tokens, header_row, note, one_shot_share, section, table_row,
};

pub fn render(view: &AnalyticsView, cx: &App) -> Div {
    let mut list = div().flex().flex_col().gap_1().child(header_row(
        &[
            ("모델", true),
            ("토큰", false),
            ("추정 비용", false),
            ("캐시 적중률", false),
            ("한 번에 끝남", false),
        ],
        cx,
    ));
    if view.report.models.is_empty() {
        list = list.child(note("기록 없음", cx));
    }
    for row in &view.report.models {
        list = list.child(table_row(
            vec![
                (row.name.clone(), true),
                (format_tokens(row.counts.total()), false),
                (view.money.format(row.cost_usd, row.unpriced_tokens), false),
                (cache_share(&row.counts), false),
                (one_shot_share(row.one_shot_turns, row.edit_turns), false),
            ],
            cx,
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section("모델 비교", list, cx))
        .child(note(
            "캐시 적중률은 입력 토큰 전체 중 캐시 읽기의 비율입니다. 추정 비용은 모델별 API 단가 기준이며, 한 번에 끝남의 귀속은 턴의 마지막 호출 모델입니다.",
            cx,
        ))
}
