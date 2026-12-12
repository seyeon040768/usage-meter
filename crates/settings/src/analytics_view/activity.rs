//! 활동: what the turns were spent on, with the share that finished in one go.

use gpui_kit::*;
use usage_meter_analytics::classify::Activity;

use super::{AnalyticsView, format_tokens, header_row, note, one_shot_share, section, table_row};

pub fn render(view: &AnalyticsView, cx: &App) -> Div {
    let mut list = div().flex().flex_col().gap_1().child(header_row(
        &[
            ("활동", true),
            ("턴", false),
            ("토큰", false),
            ("추정 비용", false),
            ("한 번에 끝남", false),
        ],
        cx,
    ));
    if view.report.activities.is_empty() {
        list = list.child(note("기록 없음", cx));
    }
    for row in &view.report.activities {
        list = list.child(table_row(
            vec![
                (activity_label(row.activity).to_owned(), true),
                (row.turns.to_string(), false),
                (format_tokens(row.counts.total()), false),
                (view.money.format(row.cost_usd, row.unpriced_tokens), false),
                (one_shot_share(row.one_shot_turns, row.edit_turns), false),
            ],
            cx,
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section("활동별", list, cx))
        .child(note(
            "활동은 프롬프트 키워드와 도구 사용으로 정한 추정치입니다. 한 번에 끝남은 파일을 고친 턴 중 도구 실패 없이, 같은 파일을 다시 고치지 않고 끝난 비율입니다.",
            cx,
        ))
}

fn activity_label(activity: Activity) -> &'static str {
    match activity {
        Activity::Debugging => "디버깅",
        Activity::Refactor => "리팩터링",
        Activity::Feature => "기능 추가",
        Activity::Coding => "코딩 (수정)",
        Activity::Testing => "테스트",
        Activity::Git => "Git",
        Activity::BuildDeploy => "빌드·배포",
        Activity::Planning => "계획",
        Activity::Delegation => "하위 에이전트 위임",
        Activity::Explore => "탐색·읽기",
        Activity::Conversation => "대화",
        Activity::General => "기타",
    }
}
