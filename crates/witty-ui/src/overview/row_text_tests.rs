//! The row text's tests: texts, row tops and the Show labels.

use witty_config::RowLayout;
use witty_protocol::{
    AttentionView, SessionId, StatusView, TabId, TerminalId, WindowId, WorkspaceId,
};

use super::list_state::Entry;
use super::row_text::*;
use super::row_types::{GroupBy, Place, Row};

#[test]
fn one_line_breakpoint() {
    assert!(!one_line(RowLayout::Auto, 519.9));
    assert!(one_line(RowLayout::Auto, 520.0));
    assert!(one_line(RowLayout::Auto, 900.0));
    assert!(one_line(RowLayout::OneLine, 200.0));
    assert!(one_line(RowLayout::OneLine, 900.0));
    assert!(!one_line(RowLayout::TwoLine, 200.0));
    assert!(!one_line(RowLayout::TwoLine, 900.0));
}

#[test]
fn short_folder_home_and_cut() {
    let home = Some("/home/u");
    assert_eq!(short_folder("/home/u/src/witty", home, 40), "~/src/witty");
    assert_eq!(short_folder("/home/u", home, 40), "~");
    // Only at a folder boundary, and only with a home.
    assert_eq!(short_folder("/home/user2/x", home, 40), "/home/user2/x");
    assert_eq!(short_folder("/home/u/x", None, 40), "/home/u/x");
    assert_eq!(short_folder("/srv/x", Some("/"), 40), "/srv/x");
    // Cut from the left: `…` and the last 19 characters, 20 in all.
    let long = format!("/{}", "abcdefghij".repeat(6));
    let long = &long[..60];
    let cut = short_folder(long, None, 20);
    assert!(cut.starts_with('\u{2026}'), "{cut}");
    assert_eq!(cut.chars().count(), 20);
    assert!(cut.ends_with(&long[60 - 19..]), "{cut}");
    // Characters, not bytes: a multibyte path is cut between them.
    let wide = "/données/ŝtatoj/ĉiuj/projektoj/ĵetaĵo";
    let cut = short_folder(wide, None, 10);
    assert_eq!(cut.chars().count(), 10);
    let tail: String = wide.chars().skip(wide.chars().count() - 9).collect();
    assert_eq!(cut, format!("\u{2026}{tail}"));
    // Short enough: unchanged.
    assert_eq!(short_folder("/srv", None, 4), "/srv");
}

fn terminal(id: u64, ws: &str, folder: Option<&str>, branch: Option<&str>) -> Row {
    Row::Terminal {
        progress: None,
        id: TerminalId::from(id),
        ws: WorkspaceId::from(1),
        tab: Some(TabId::from(id)),
        title: format!("t{id}"),
        ws_name: ws.to_owned(),
        folder: folder.map(str::to_owned),
        status: StatusView::Done,
        asks: None,
        branch: branch.map(str::to_owned),
        attention: AttentionView::default(),
        here: false,
        grouped: false,
    }
}

#[test]
fn texts_status_view_parts() {
    let rows = [
        Row::StatusHeader {
            status: StatusView::Done,
            count: 2,
        },
        terminal(1, "witty", Some("/home/u/src/witty"), Some("main")),
        terminal(2, "notes", None, None),
    ];
    let t = texts(&rows, GroupBy::Status, Some("/home/u"));
    assert_eq!(t[0].main, "Done");
    assert_eq!(t[0].detail, "2");
    assert!(!t[0].by_status);

    let git = &t[1];
    assert!(git.by_status);
    assert_eq!(git.main, "t1");
    assert_eq!(git.prefix, "witty \u{203a}");
    assert_eq!(git.folder, "~/src/witty");
    assert_eq!(git.branch, "main");
    assert_eq!(git.sub, "witty \u{b7} ~/src/witty \u{b7} main");
    assert_eq!(git.status_word, None);
    assert_eq!(git.heading, "t1 \u{2014} witty");

    let bare = &t[2];
    assert!(bare.by_status);
    assert_eq!(bare.prefix, "notes \u{203a}");
    assert_eq!(bare.folder, "");
    assert_eq!(bare.branch, "");
    assert_eq!(bare.sub, "notes");

    // The workspace view: no status-view parts, a status word instead.
    let rows = [
        Row::Workspace {
            id: WorkspaceId::from(1),
            name: "witty".to_owned(),
            repo_line: String::new(),
            place: Place::Detached,
            here: false,
            collapsed: false,
        },
        terminal(1, "witty", Some("/home/u/src/witty"), Some("main")),
    ];
    let t = texts(&rows, GroupBy::Workspace, Some("/home/u"));
    assert!(!t[1].by_status);
    assert_eq!(t[1].prefix, "");
    assert_eq!(t[1].sub, "");
    assert_eq!(t[1].detail, "main");
    assert_eq!(t[1].status_word, Some("Done"));
}

#[test]
fn texts_follow_the_grouping_not_the_row_order() {
    let home = Some("/home/u");
    let by_status = |rows: &[Row], group| -> Vec<bool> {
        texts(rows, group, home)
            .iter()
            .map(|t| t.by_status)
            .collect()
    };
    let closed = || {
        [
            Row::ClosedHeader {
                count: 1,
                collapsed: false,
            },
            Row::Closed {
                session: SessionId::from(9),
                title: "htop".to_owned(),
                cwd: Some("/home/u/src".to_owned()),
                has_command: true,
            },
        ]
    };

    // The status view: a terminal row with no heading before it is still
    // the status view's.
    let lone = [terminal(
        1,
        "witty",
        Some("/home/u/src/witty"),
        Some("main"),
    )];
    let t = texts(&lone, GroupBy::Status, home);
    assert!(t[0].by_status);
    assert_eq!(t[0].prefix, "witty \u{203a}");
    assert_eq!(t[0].sub, "witty \u{b7} ~/src/witty \u{b7} main");
    assert_eq!(t[0].status_word, None);

    // A pinned row (idle, kept under Done), then Quiet folded.
    let mut pinned = terminal(2, "notes", None, None);
    if let Row::Terminal { status, .. } = &mut pinned {
        *status = StatusView::Idle;
    }
    let rows = [
        Row::StatusHeader {
            status: StatusView::Done,
            count: 1,
        },
        pinned,
        Row::QuietHeader {
            count: 1,
            collapsed: true,
        },
    ];
    assert_eq!(by_status(&rows, GroupBy::Status), [false, true, false]);
    let t = texts(&rows, GroupBy::Status, home);
    assert_eq!((t[1].sub.as_str(), t[1].status_word), ("notes", None));
    assert_eq!((t[2].main.as_str(), t[2].detail.as_str()), ("Quiet", "1"));

    // Recently closed after the status rows does not end the status view.
    let [header, session] = closed();
    let rows = [
        Row::StatusHeader {
            status: StatusView::Done,
            count: 1,
        },
        terminal(1, "witty", None, None),
        header,
        session,
        terminal(3, "ops", None, None),
    ];
    assert_eq!(
        by_status(&rows, GroupBy::Status),
        [false, true, false, false, true]
    );

    // The workspace view: no terminal is the status view's, not even one
    // after a status heading; its closed rows read as before.
    let [header, session] = closed();
    let rows = [
        Row::StatusHeader {
            status: StatusView::Done,
            count: 1,
        },
        terminal(1, "witty", Some("/home/u/src/witty"), Some("main")),
        header,
        session,
    ];
    assert_eq!(
        by_status(&rows, GroupBy::Workspace),
        [false, false, false, false]
    );
    let t = texts(&rows, GroupBy::Workspace, home);
    assert_eq!(t[1].prefix, "");
    assert_eq!(t[1].detail, "main");
    assert_eq!(t[1].status_word, Some("Done"));
    assert_eq!(t[2].main, "Recently Closed (1)");
    assert_eq!(
        (t[3].main.as_str(), t[3].detail.as_str()),
        ("htop", "~/src")
    );
    assert_eq!(t[3].depth, 1);
}

fn header(repo_line: &str, place: Place, here: bool) -> Row {
    Row::Workspace {
        id: WorkspaceId::from(1),
        name: "notes".to_owned(),
        repo_line: repo_line.to_owned(),
        place,
        here,
        collapsed: false,
    }
}

#[test]
fn workspace_header_texts() {
    let rows = [
        header("witty \u{b7} main", Place::Window(WindowId::from(1)), true),
        header("\u{b7} main", Place::Window(WindowId::from(2)), false),
        header("", Place::Detached, false),
    ];
    let t = texts(&rows, GroupBy::Workspace, None);
    let parts: Vec<(&str, &str, &str, &str)> = t
        .iter()
        .map(|t| {
            (
                t.main.as_str(),
                t.repo.as_str(),
                t.detail.as_str(),
                t.sub.as_str(),
            )
        })
        .collect();
    assert_eq!(
        parts,
        [
            (
                "notes",
                "witty \u{b7} main",
                "this window",
                "witty \u{b7} main \u{b7} this window"
            ),
            (
                "notes",
                "\u{b7} main",
                "another window",
                "main \u{b7} another window"
            ),
            ("notes", "", "detached", "detached"),
        ]
    );
}

#[test]
fn row_tops_follow_line_mode() {
    let rows = [
        Row::StatusHeader {
            status: StatusView::Done,
            count: 2,
        },
        terminal(1, "a", None, None),
        terminal(2, "a", None, None),
        Row::QuietHeader {
            count: 1,
            collapsed: false,
        },
        terminal(3, "b", None, None),
    ];
    let tops = tops_of(&rows, GroupBy::Status, lines(RowLayout::TwoLine, 900.0));
    let (h, h2) = (ROW_H, ROW2_H);
    let want = [
        0.0,
        h,
        h + h2,
        h + 2.0 * h2,
        2.0 * h + 2.0 * h2,
        2.0 * h + 3.0 * h2,
    ];
    assert_eq!(tops, want);
    let tops = tops_of(&rows, GroupBy::Status, lines(RowLayout::OneLine, 300.0));
    let want: Vec<f32> = (0..=5u8).map(|n| f32::from(n) * h).collect();
    assert_eq!(tops, want);
}

#[test]
fn rows_in_view_cover_the_viewport() {
    let tops = at(&[0.0, 10.0, 30.0, 40.0]);
    assert_eq!(rows_in_view(&tops, 60.0, 0.0, 100.0), 0..4);
    assert_eq!(rows_in_view(&tops, 60.0, 10.0, 30.0), 1..2);
    assert_eq!(rows_in_view(&tops, 60.0, 15.0, 35.0), 1..3);
    assert_eq!(rows_in_view(&tops, 60.0, 70.0, 90.0), 4..4);
    assert_eq!(rows_in_view(&[], 0.0, 0.0, 10.0), 0..0);
}

/// Each row's top under `lines`, then the list's height, for `rows` built
/// under `group`.
pub(super) fn tops_of(rows: &[Row], group: GroupBy, lines: Lines) -> Vec<f32> {
    let texts = texts(rows, group, None);
    let mut entries: Vec<Entry> = rows
        .iter()
        .cloned()
        .zip(texts)
        .map(|(row, text)| Entry {
            row,
            text,
            top: 0.0,
        })
        .collect();
    let height = set_tops(&mut entries, lines);
    entries.iter().map(|e| e.top).chain([height]).collect()
}

/// Notice rows at `tops`.
fn at(tops: &[f32]) -> Vec<Entry> {
    tops.iter()
        .map(|&top| Entry {
            row: Row::Notice {
                text: String::new(),
                detail: None,
            },
            text: RowText::default(),
            top,
        })
        .collect()
}
