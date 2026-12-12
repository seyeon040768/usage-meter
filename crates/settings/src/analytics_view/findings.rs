//! 절감 제안: patterns that look like waste, with the rule's basis next to each. Only the
//! premium-model rule states a saving in money; the others only count occurrences.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::*;
use usage_meter_analytics::money::Money;
use usage_meter_analytics::optimize::{Finding, Kind};

use super::{AnalyticsView, note, section};

pub fn render(view: &AnalyticsView, cx: &App) -> Div {
    let mut list = div().flex().flex_col();
    if view.findings.is_empty() {
        list = list.child(note("지금 기준으로 낭비 신호가 없습니다.", cx));
    }
    for finding in &view.findings {
        list = list.child(finding_row(finding, &view.money, cx));
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(section("절감 제안", list, cx))
        .child(note(
            "임계값을 넘은 패턴을 알려 주는 휴리스틱입니다. 금액은 고가 모델 항목에만 계산하며, 나머지는 발생 횟수만 보여 줍니다.",
            cx,
        ))
}

fn finding_row(finding: &Finding, money: &Money, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let saving = match finding.est_saving_usd {
        Some(usd) => format!("추정 절감 {}", money.format(usd, 0)),
        None => "금액 추정 없음".to_owned(),
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(kind_label(finding.kind)),
                )
                .child(div().text_sm().text_color(muted).child(saving)),
        )
        .child(div().text_sm().truncate().child(finding.subject.clone()))
        .child(div().text_xs().text_color(muted).child(format!(
            "{} · {}",
            count_text(finding),
            kind_basis(finding.kind)
        )))
}

fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::RepeatedRead => "같은 파일 반복 읽기",
        Kind::LowCacheHit => "캐시 적중률 낮음",
        Kind::PremiumModelForSimpleTurns => "단순 작업에 고가 모델",
        Kind::FailureLoop => "도구 실패 연쇄",
        Kind::LargeContext => "컨텍스트가 큰 세션",
    }
}

fn count_text(finding: &Finding) -> String {
    let n = finding.count;
    match finding.kind {
        Kind::RepeatedRead => format!("{n}회 읽음"),
        Kind::FailureLoop => format!("{n}회 연속 실패"),
        Kind::LowCacheHit | Kind::PremiumModelForSimpleTurns | Kind::LargeContext => {
            format!("{n}회 호출")
        }
    }
}

fn kind_basis(kind: Kind) -> &'static str {
    match kind {
        Kind::RepeatedRead => {
            "한 세션에서 같은 파일을 5회 이상 읽었습니다. 구간이 다를 수 있습니다."
        }
        Kind::LowCacheHit => "입력 토큰이 100만 이상인데 캐시 읽기 비율이 50% 미만입니다.",
        Kind::PremiumModelForSimpleTurns => {
            "탐색·Git·대화·빌드 턴에 Opus/Fable을 썼습니다. 금액은 같은 토큰을 Sonnet 5.5 단가로 계산한 차이입니다."
        }
        Kind::FailureLoop => "한 턴에서 도구 실패가 3회 이상 이어졌습니다.",
        Kind::LargeContext => {
            "호출당 평균 입력이 20만 토큰을 넘습니다. 긴 세션은 정리하거나 새 세션을 고려해 보세요."
        }
    }
}
