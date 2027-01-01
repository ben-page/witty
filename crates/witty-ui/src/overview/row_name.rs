//! A row's name for a screen reader, which reads no colours, markers or columns: what the row shows, status included.
//! Built only while a reader is connected.

use egui::accesskit::Role;
use egui::{Response, WidgetInfo};
use witty_protocol::AttentionView;

use super::row_text::{RowText, status_heading};
use super::row_types::Row;

/// Tells a reader of `row`, drawn as `resp` with the texts `text`.
pub(super) fn describe(resp: &Response, row: &Row, text: &RowText, selected: bool) {
    resp.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, name(row, text)));
    resp.ctx.accesskit_node_builder(resp.id, |node| {
        node.set_selected(selected);
    });
}

/// What `row` shows, the most telling first.
fn name(row: &Row, text: &RowText) -> String {
    let fold = |folded: &bool| if *folded { "folded" } else { "" };
    let count: String;
    let parts: [&str; 7] = match row {
        Row::Notice { text, detail } => [
            text,
            detail.as_deref().unwrap_or_default(),
            "",
            "",
            "",
            "",
            "",
        ],
        Row::Workspace {
            name, collapsed, ..
        } => {
            let repo = text.repo.trim_start_matches(['\u{b7}', ' ']);
            [
                name,
                "workspace",
                repo,
                &text.detail,
                fold(collapsed),
                "",
                "",
            ]
        }
        Row::Group { label, .. } => [label, "", "", "", "", "", ""],
        Row::StatusHeader { .. } => [&text.main, &text.detail, "", "", "", "", ""],
        Row::QuietHeader { collapsed, .. } => {
            [&text.main, &text.detail, fold(collapsed), "", "", "", ""]
        }
        Row::Terminal {
            title,
            ws_name,
            folder,
            status,
            asks,
            branch,
            attention,
            ..
        } => {
            // The workspace view shows a terminal's workspace and folder in the rows above it.
            let (ws_name, folder) = if text.by_status {
                (ws_name.as_str(), folder.as_deref().unwrap_or_default())
            } else {
                ("", "")
            };
            let attention = match attention {
                AttentionView::Muted => "muted",
                AttentionView::Watched => "watched",
                AttentionView::Normal => "",
            };
            [
                title,
                status_heading(*status),
                asks.as_deref().unwrap_or_default(),
                ws_name,
                folder,
                branch.as_deref().unwrap_or_default(),
                attention,
            ]
        }
        Row::ClosedHeader {
            count: n,
            collapsed,
        } => {
            count = n.to_string();
            ["Recently Closed", &count, fold(collapsed), "", "", "", ""]
        }
        Row::Closed { title, cwd, .. } => {
            let cwd = cwd.as_deref().unwrap_or_default();
            [title, cwd, "", "", "", "", ""]
        }
    };
    let mut name = String::new();
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        if !name.is_empty() {
            name.push_str(", ");
        }
        name.push_str(part);
    }
    name
}

#[cfg(test)]
mod tests {
    use witty_protocol::{StatusView, TerminalId, WorkspaceId};

    use super::*;
    use crate::overview::row_text::texts;
    use crate::overview::row_types::GroupBy;

    fn named(row: &Row, group: GroupBy) -> String {
        let text = texts(std::slice::from_ref(row), group, None).remove(0);
        name(row, &text)
    }

    #[test]
    fn a_terminal_says_what_its_agent_asks_and_where_it_is() {
        let row = || Row::Terminal {
            id: TerminalId::from(1),
            ws: WorkspaceId::from(1),
            tab: None,
            title: "build".to_owned(),
            ws_name: "garden".to_owned(),
            folder: Some("/srv/garden".to_owned()),
            status: StatusView::NeedsYou,
            asks: Some("Run the tests?".to_owned()),
            progress: None,
            branch: Some("main".to_owned()),
            attention: AttentionView::Muted,
            here: true,
            grouped: false,
        };
        assert_eq!(
            named(&row(), GroupBy::Status),
            "build, Needs you, Run the tests?, garden, /srv/garden, main, muted"
        );
        assert_eq!(
            named(&row(), GroupBy::Workspace),
            "build, Needs you, Run the tests?, main, muted"
        );
    }

    #[test]
    fn a_notice_and_a_folded_heading_say_all_they_show() {
        let notice = Row::Notice {
            text: "The list is cut".to_owned(),
            detail: Some("Close some terminals".to_owned()),
        };
        assert_eq!(
            named(&notice, GroupBy::Status),
            "The list is cut, Close some terminals"
        );
        let closed = Row::ClosedHeader {
            count: 3,
            collapsed: true,
        };
        assert_eq!(
            named(&closed, GroupBy::Status),
            "Recently Closed, 3, folded"
        );
    }
}
