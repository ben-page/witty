//! File Tree interactions through the window and its asynchronous read queue.
//! The `sorting` tests cover the footer, preview and directory paging.
mod sorting;
use super::*;
use witty_protocol::review::{
    NamedPath, PathKey,
    explore::{Entry, Page, Request, Tree},
};

fn reply(
    app: &mut ClientApp,
    folder: Option<NamedPath>,
    entries: &[(&str, u32)],
) -> Vec<NamedPath> {
    directory_reply(app, folder, entries, false)
}

fn directory_reply(
    app: &mut ClientApp,
    folder: Option<NamedPath>,
    entries: &[(&str, u32)],
    more: bool,
) -> Vec<NamedPath> {
    app.frame(FrameIn::idle());
    let (request, query) = read_sent(app);
    let GitQuery::Explore(q) = query else {
        panic!("expected tree, got {query:?}")
    };
    let Request::Tree {
        at,
        folder: key,
        page,
        sort,
    } = *q
    else {
        panic!("expected directory")
    };
    assert_eq!(sort, app.client_state.tree_sort);
    assert_eq!(key, folder.as_ref().map(|p| p.key));
    let paths: Vec<_> = (0..)
        .zip(entries)
        .map(|(index, (name, _))| NamedPath {
            label: WireText::cut(*name),
            key: PathKey { request, index },
        })
        .collect();
    let entries = paths
        .iter()
        .zip(entries)
        .map(|(path, (_, mode))| Entry {
            path: path.clone(),
            mode: *mode,
            oid: at.clone(),
            size: None,
        })
        .collect();
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.unwrap(),
        tab: TabId(9),
        request,
        answer: GitAnswer::Explore(Box::new(Page::Tree(Tree {
            at,
            folder,
            entries: witty_protocol::WireVec::cut(entries),
            page,
            sort,
            more,
            ..Tree::default()
        }))),
    });
    app.frame(FrameIn::idle());
    paths
}

const DIR: u32 = witty_core::git::explore::DIRECTORY;
const FILE: u32 = 0o100_644;

fn root() -> (ClientApp, NamedPath) {
    let mut app = menus::board();
    click(&mut app, "File Tree");
    let paths = reply(&mut app, None, &[("src", DIR), ("README", FILE)]);
    app.take_sent(); // The initial reply also triggers recovery of any interrupted operation.
    (app, paths[0].clone())
}

#[test]
fn single_click_expands_in_place_and_nested_preview_keeps_the_tree() {
    let (mut app, src) = root();
    click(&mut app, "src");
    let nested = reply(&mut app, Some(src), &[("src/lib", DIR)]);
    let out = app.frame(FrameIn::idle());
    assert!(text(&out, "lib").1.left() > text(&out, "src").1.left());
    text(&out, "README");
    click(&mut app, "lib");
    let files = reply(
        &mut app,
        Some(nested[0].clone()),
        &[("src/lib/mod.rs", FILE)],
    );
    click(&mut app, "mod.rs");
    let out = app.frame(FrameIn::idle());
    text(&out, "src");
    text(&out, "README");
    assert!(matches!(read_sent(&app).1, GitQuery::Explore(q)
        if matches!(*q, Request::Content { path, .. } if path == files[0].key)));
    app.frame(FrameIn::idle().after(0.6));
    click(&mut app, "src");
    let out = app.frame(FrameIn::idle());
    text(&out, "README");
    assert!(
        !shapes(&out)
            .into_iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "lib"))
    );
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::GitRead { .. }))
    );
}

#[test]
fn double_click_or_open_folder_switches_the_root() {
    for context in [false, true] {
        let (mut app, src) = root();
        if context {
            menus::menu(&mut app, "src");
            click(&mut app, "Open folder");
        } else {
            click(&mut app, "src");
            app.frame(FrameIn::idle().after(0.02));
            app.take_sent();
            click(&mut app, "src");
        }
        reply(&mut app, Some(src), &[("src/lib", DIR)]);
        let out = app.frame(FrameIn::idle());
        text(&out, "Up");
        text(&out, "lib");
        click(&mut app, "Up");
        reply(&mut app, None, &[("src", DIR)]);
    }
}

#[test]
fn file_browser_opens_head_in_a_full_tab_and_keeps_that_view_on_refresh() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().unwrap().clone();
    app.run(crate::command::Command::FileBrowser(Some(term(1))));
    assert!(app.take_sent().contains(&ClientMsg::OpenGit {
        workspace: ws.id,
        target: GitOpen::Browser(Some(term(1))),
        another: true,
    }));
    app.profiles.home = Some("/home/me/".into());
    let mut browser = tab(9);
    if let TabContentView::Git { page, folder, .. } = &mut browser.content {
        *folder = WirePath::new("/home/me/repo");
        *page = GitPageView::Browser;
    }
    ws.tabs.try_push(browser).unwrap();
    ws.active_tab = 1;
    app.show(ws);
    app.take_sent();
    for ch in ["a", "b"] {
        let view = app.git.views.get_mut(&TabId(9)).unwrap();
        let head = WireText::cut(ch.repeat(40));
        view.pending = None;
        view.refresh_at = 60.;
        view.receive(
            2,
            &GitQuery::Refresh,
            GitAnswer::Snapshot(Box::new(GitSnapshot {
                head: Some(head.clone()),
                commits: [GitCommit {
                    oid: head,
                    subject: WireText::cut("Graph row"),
                    ..GitCommit::default()
                }]
                .into(),
                ..GitSnapshot::default()
            })),
        );
        assert_eq!(view.page(), GitPageView::Browser);
        assert!(
            matches!(view.selected(),Some(GitQuery::Explore(q)) if matches!(*q,Request::Tree { ref at, folder: None, .. } if at.starts_with(ch)))
        );
        let paths = reply(&mut app, None, &[("source", DIR)]);
        if ch == "b" {
            // The open folder is still present at the new HEAD.
            reply(
                &mut app,
                Some(paths[0].clone()),
                &[("source/main.rs", FILE)],
            );
            let out = app.frame(FrameIn::idle());
            text(&out, "Files · source");
            text(&out, "main.rs");
            break;
        }
        let out = app.frame(FrameIn::idle());
        let source = text(&out, "source").1;
        let path = text(&out, "/").1;
        let field = shapes(&out)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r)
                    if r.fill == app.chrome.field
                        && r.stroke.color == app.chrome.field_edge
                        && r.rect.contains_rect(path) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("tree location field");
        assert!(field.bottom() <= source.top());
        assert!(
            (field.left() - app.mirror.area().left() - 8.).abs() < 1.,
            "{field:?}"
        );
        text(&out, "Files · ~/repo");
        assert!(!shapes(&out).into_iter().any(|s| matches!(s, egui::Shape::Text(t) if matches!(t.galley.text(), "Graph row" | "Working Copy" | "File Tree"))));
        click(&mut app, "source");
        reply(
            &mut app,
            Some(paths[0].clone()),
            &[("source/main.rs", FILE)],
        );
        text(&app.frame(FrameIn::idle()), "main.rs");
        menus::menu(&mut app, "source");
        click(&mut app, "Open folder");
        let opened = reply(
            &mut app,
            Some(paths[0].clone()),
            &[("source/main.rs", FILE)],
        );
        text(&app.frame(FrameIn::idle()), "Files · source");
        click(&mut app, "main.rs");
        file_reply(&mut app, &opened[0]);
        text(&app.frame(FrameIn::idle()), "Files · source/main.rs");
        click(&mut app, "Back");
        text(&app.frame(FrameIn::idle()), "Files · source");
    }
}

#[test]
fn context_menu_stays_on_the_file_when_a_folder_above_it_finishes_loading() {
    let (mut app, src) = root();
    click(&mut app, "src");
    let pos = text(&app.frame(FrameIn::idle()), "README").1.center();
    point(&mut app, pos, PointerButton::Secondary);
    app.frame(FrameIn::idle());
    text(&app.frame(FrameIn::idle()), "View file");
    reply(&mut app, Some(src.clone()), &[("src/nested", DIR)]);
    click(&mut app, "View file");
    app.frame(FrameIn::idle());
    let readme = PathKey {
        request: src.key.request,
        index: 1,
    };
    assert!(matches!(read_sent(&app).1, GitQuery::Explore(q)
        if matches!(*q, Request::Content { path, .. } if path == readme)));
}

fn file_reply(app: &mut ClientApp, file: &NamedPath) {
    use witty_protocol::review::explore::{Anchor, Content, Format, Line};
    app.frame(FrameIn::idle());
    let (request, query) = read_sent(app);
    let GitQuery::Explore(q) = query else {
        panic!("expected preview")
    };
    let Request::Content {
        at, path, blame, ..
    } = *q
    else {
        panic!("expected file")
    };
    assert_eq!(path, file.key);
    let content = Content {
        at,
        path: NamedPath {
            key: PathKey { request, index: 0 },
            label: file.label.clone(),
        },
        blame,
        line: 1,
        expanded: false,
        mode: FILE,
        size: 12,
        format: Format::Text,
        first: 1,
        total: 1,
        lines: [Line {
            text: WireText::cut("fn main() {}"),
            origin: None,
        }]
        .into(),
        incomplete: false,
        anchor: Anchor::Requested,
    };
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.unwrap(),
        tab: TabId(9),
        request,
        answer: GitAnswer::Explore(Box::new(Page::Content(content))),
    });
    let out = app.frame(FrameIn::idle());
    text(&out, "fn main() {}");
}

#[test]
fn back_and_forward_restore_expanded_tree_with_file_preview() {
    let (mut app, src) = root();
    click(&mut app, "src");
    let files = reply(
        &mut app,
        Some(src),
        &[("src/main.rs", FILE), ("src/lib.rs", FILE)],
    );
    click(&mut app, "main.rs");
    file_reply(&mut app, &files[0]);
    let out = app.frame(FrameIn::idle());
    text(&out, "README");
    text(&out, "lib.rs");
    click(&mut app, "Back");
    let tree = app.frame(FrameIn::idle());
    text(&tree, "README");
    text(&tree, "lib.rs");
    click(&mut app, "Forward");
    file_reply(&mut app, &files[0]);
    let out = app.frame(FrameIn::idle());
    text(&out, "README");
    text(&out, "lib.rs");

    // Leave this tree entirely. Back needs to restore the original folder and preview.
    menus::menu(&mut app, "src");
    click(&mut app, "Open folder");
    app.frame(FrameIn::idle());
    read_sent(&app);
    click(&mut app, "Back");
    file_reply(&mut app, &files[0]);
    let out = app.frame(FrameIn::idle());
    text(&out, "README");
    text(&out, "lib.rs");
}

#[test]
fn refresh_reopens_expanded_directories_and_the_file_using_new_handles() {
    let (mut app, src) = root();
    click(&mut app, "src");
    reply(&mut app, Some(src), &[("src/lib.rs", FILE)]);
    click(&mut app, "lib.rs");
    app.frame(FrameIn::idle());
    app.take_sent();
    click(&mut app, "Refresh");
    let (request, query) = read_sent(&app);
    assert_eq!(query, GitQuery::Refresh);
    let board = app.git.views[&TabId(9)].board.as_ref().unwrap();
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.unwrap(),
        tab: TabId(9),
        request,
        answer: GitAnswer::Snapshot(board.data.clone()),
    });
    let fresh = reply(&mut app, None, &[("README", FILE), ("src", DIR)]);
    let files = reply(&mut app, Some(fresh[1].clone()), &[("src/lib.rs", FILE)]);
    assert!(
        matches!(read_sent(&app).1, GitQuery::Explore(q) if matches!(*q, Request::Content { path, .. } if path == files[0].key))
    );
    let out = app.frame(FrameIn::idle());
    text(&out, "lib.rs");
}

#[test]
fn refresh_reopens_standalone_blame_on_a_fresh_tree_entry() {
    let (mut app, _) = root();
    click(&mut app, "README");
    let view = app.git.views.get_mut(&TabId(9)).unwrap();
    let at = view.review.here.commit.clone().unwrap();
    let path = NamedPath {
        key: PathKey {
            request: 37,
            index: 0,
        },
        label: WireText::cut("README"),
    };
    view.review.listing = None;
    view.review.explorer = None;
    view.navigate(review::Intent::Blame {
        at,
        path: path.clone(),
    });
    app.take_sent();
    file_reply(&mut app, &path);
    click(&mut app, "Refresh");
    let (request, _) = read_sent(&app);
    let board = app.git.views[&TabId(9)].board.as_ref().unwrap();
    app.handle(ServerMsg::GitResult {
        workspace: app.git.workspace.unwrap(),
        tab: TabId(9),
        request,
        answer: GitAnswer::Snapshot(board.data.clone()),
    });
    let files = reply(&mut app, None, &[("README", FILE)]);
    assert!(
        matches!(read_sent(&app).1, GitQuery::Explore(q) if matches!(*q, Request::Content { path, blame: true, .. } if path == files[0].key))
    );
}
