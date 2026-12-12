//! 도구: which tools, MCP servers and shell commands were called, and how often they failed.

use gpui_kit::*;
use usage_meter_analytics::aggregate::ToolRow;

use super::{AnalyticsView, header_row, note, section, table_row};

const TOOL_ROWS: usize = 15;

pub fn render(view: &AnalyticsView, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(tool_table("도구별", &view.report.tools, cx))
        .child(tool_table("MCP 서버별", &view.report.mcp_servers, cx))
        .child(tool_table(
            "셸 명령별 (첫 단어)",
            &view.report.shell_commands,
            cx,
        ))
}

fn tool_table(title: &'static str, rows: &[ToolRow], cx: &App) -> Div {
    let mut list = div().flex().flex_col().gap_1().child(header_row(
        &[("이름", true), ("호출", false), ("실패", false)],
        cx,
    ));
    if rows.is_empty() {
        list = list.child(note("기록 없음", cx));
    }
    for row in rows.iter().take(TOOL_ROWS) {
        list = list.child(table_row(
            vec![
                (row.name.clone(), true),
                (row.calls.to_string(), false),
                (row.failures.to_string(), false),
            ],
            cx,
        ));
    }
    section(title, list, cx)
}
