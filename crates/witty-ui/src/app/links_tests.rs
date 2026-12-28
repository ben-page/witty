//! Hover, arm and the pill, through the real `ClientApp` (see `test_support`), and the pill's text;
//! this file holds the helpers, and `hover`, `repaint` (what a repaint keeps), `pill`, `opens`,
//! `media` (the interactive card),
//! `late_opener` (an opener that fails after it started), `desktop`, `desktop_pill` (the pill says
//! when the desktop won't take a file) and `editor_in_tab` (the `[links] editor_in_tab` switch) the
//! tests.

use std::sync::Arc;

use egui::{CursorIcon, Modifiers, PointerButton, Pos2, Rect, vec2};
use witty_platform::{DesktopApp, ShellEditor};
use witty_preview::{FileFacts, FileKind};
use witty_protocol::{
    ClientMsg, EncodedRow, LaunchCwd, LaunchPlace, LaunchSpec, LayoutNode, LinkTargetView,
    LinkView, MouseKind, MouseMode, Pos, PosRange, Run, ScreenView, ServerMsg, TabView, TermUpdate,
    WireText, WorkspaceView,
};
use witty_render::{LinkLook, SelRange};

use super::ClientApp;
use super::link_worker::LinkWorker;
use super::test_support::{
    AREA, CELL_PX, DesktopCall, FakeDesktop, FakeFiles, FrameIn, term, term_view,
};
use crate::cell::Cell;
use crate::links::{DesktopCheck, Opener, PillText, pill_text};

mod desktop;
mod desktop_pill;
mod editor_in_tab;
mod hover;
mod late_opener;
mod media;
mod opens;
mod pill;
mod repaint;

/// A workspace whose one tab shows terminal 1 alone.
fn one_pane() -> WorkspaceView {
    let mut tab = TabView::default();
    tab.content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [LayoutNode::Leaf(term(1))].into(),
        },
        focused: term(1),
    };
    let mut ws = WorkspaceView::default();
    ws.tabs = [tab].into();
    ws
}

/// Terminal 1 alone, 80 × 24 with 10 lines of scrollback, live.
fn app() -> ClientApp {
    let mut app = ClientApp::for_test();
    // Exercise direct editor and desktop dispatch unless a test requests the preview.
    app.settings.get_mut().links.open_text_file_previews = false;
    app.settings.get_mut().links.open_image_file_previews = false;
    app.show(one_pane());
    app.add_term(term(1), term_view(80, 24, 10, 0));
    // A frame lays the window out (its chrome included), as positions are read from it; what
    // the first frame sends by itself is dropped.
    app.settle();
    app
}

/// The rect of terminal 1's cell (`col`, `row`).
fn cell_rect(app: &ClientApp, col: u16, row: u16) -> Rect {
    let (inner, _) = app.pane_rects(term(1));
    let min = inner.min + vec2(f32::from(col) * CELL_PX.0, f32::from(row) * CELL_PX.1);
    Rect::from_min_size(min, vec2(CELL_PX.0, CELL_PX.1))
}

/// The middle of terminal 1's cell (`col`, `row`).
fn at(app: &ClientApp, col: u16, row: u16) -> Pos2 {
    cell_rect(app, col, row).center()
}

/// The position of terminal 1's cell (`col`, `row`) (its rows start at lines 0, 1, 2, …).
fn p(col: u16, row: u16) -> Pos {
    Pos::new(ScreenView::Primary, u64::from(row), u32::from(col))
}

/// The `LinkAt` requests sent since the last call: (id, position).
fn requests(app: &ClientApp) -> Vec<(u32, Pos)> {
    app.take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::LinkAt {
                term: t,
                request,
                at,
            } if t == term(1) => Some((request, at)),
            _ => None,
        })
        .collect()
}

/// The one request sent since the last call.
fn one_request(app: &ClientApp) -> (u32, Pos) {
    let r = requests(app);
    assert_eq!(r.len(), 1, "{r:?}");
    r[0]
}

/// A link over row `row`, columns `c0..=c1`, naming `target`.
fn link(row: u16, c0: u16, c1: u16, target: LinkTargetView) -> LinkView {
    LinkView::new(vec![PosRange::new(p(c0, row), p(c1, row))], target)
}

fn url(row: u16, c0: u16, c1: u16) -> LinkView {
    link(
        row,
        c0,
        c1,
        LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example/x")),
    )
}

fn file(row: u16, c0: u16, c1: u16, path: &str) -> LinkView {
    let target = LinkTargetView::File {
        path: WireText::try_new(path).expect("a short path"),
        line: None,
        col: None,
    };
    link(row, c0, c1, target)
}

/// The server answers request `request` in terminal 1 with `link`.
fn answer(app: &mut ClientApp, request: u32, link: Option<LinkView>) {
    app.inbox.push(ServerMsg::Link {
        term: term(1),
        request,
        link,
    });
    app.drain();
}

/// Terminal 1's link as its grid will draw it, after the frame's sync.
fn grid_link(app: &mut ClientApp) -> Option<(Vec<SelRange>, LinkLook)> {
    app.sync_link_view();
    app.mirror
        .term(term(1))
        .expect("a screen")
        .grid
        .link
        .clone()
}

/// The pointer at terminal 1's cell (`col`, `row`), hovering a URL over row `row`, columns
/// `c0..=c1`.
fn hovering_url(app: &mut ClientApp, col: u16, row: u16, c0: u16, c1: u16) {
    app.move_to(at(app, col, row));
    let (id, _) = one_request(app);
    answer(app, id, Some(url(row, c0, c1)));
    assert!(app.links.hover().is_some(), "hovering");
}

/// An update of terminal 1 at its size and positions, writing each `(row, text)` of `rows`,
/// scrolled back `offset`.
fn update(app: &ClientApp, rows: &[(u16, &str)], offset: u32) -> ServerMsg {
    let v = &app.mirror.term(term(1)).expect("a screen");
    let mut u = TermUpdate::default();
    u.term = term(1);
    u.cols = v.grid.cols();
    u.rows = v.grid.rows();
    u.history = v.history;
    u.viewport_offset = offset;
    u.row_starts = Some(v.row_starts.clone());
    u.changed = rows
        .iter()
        .map(|&(index, text)| {
            let mut run = Run::default();
            run.text = text.into();
            let mut r = EncodedRow::default();
            r.index = index;
            r.runs = vec![run];
            r
        })
        .collect();
    ServerMsg::TermUpdate(u)
}

/// Text that differs from what a row of [`app`]'s terminal shows in its first 17 columns.
const REDRAWN: &str = "a new row of text";

/// Terminal 1 shows `rows` (`(row, text)`), written by an update as the server sends it.
fn write_rows(app: &mut ClientApp, rows: &[(u16, &str)]) {
    let offset = app.mirror.term(term(1)).expect("a screen").viewport_offset;
    let u = update(app, rows, offset);
    app.inbox.push(u);
    app.drain();
}

/// Terminal 1 with row 2 showing "  /p/a.rs" and a text file link over row 2, columns 2..=8, whose
/// worker reply is ready but not yet applied (the inline worker answers when the job is sent).
fn checking_a_file() -> ClientApp {
    let mut app = app();
    write_rows(&mut app, &[(2, CHECKED_ROW)]);
    let text = facts(FileKind::Text, "text/plain");
    let files = FakeFiles::with(&[("/p/a.rs", Some(text))]);
    app.link_worker = LinkWorker::inline(files, Arc::new(FakeDesktop::default()));
    app.move_to(at(&app, 3, 2));
    let (a, _) = one_request(&app);
    answer(&mut app, a, Some(file(2, 2, 8, "/p/a.rs")));
    assert!(app.links.hover().is_none(), "waiting on the worker");
    app
}

/// Row 2 of [`checking_a_file`]'s terminal.
const CHECKED_ROW: &str = "  /p/a.rs";

/// The next frame's time.
fn next(app: &ClientApp) -> f64 {
    app.ctx.input(|i| i.time) + 1.0
}

fn facts(kind: FileKind, mime: &str) -> FileFacts {
    FileFacts {
        kind,
        mime: Some(mime.into()),
    }
}

fn file_target(path: &str, line: Option<u32>) -> LinkTargetView {
    LinkTargetView::File {
        path: WireText::try_new(path).expect("a short path"),
        line,
        col: None,
    }
}

/// The fake desktop's opening calls (`default_app` and `file_type` lookups left out).
fn opened(desktop: &FakeDesktop) -> Vec<DesktopCall> {
    desktop
        .calls()
        .into_iter()
        .filter(|c| !matches!(c, DesktopCall::DefaultApp(_) | DesktopCall::FileType(_)))
        .collect()
}

/// Terminal 1 with a worker over `files` and a recording desktop.
fn app_with(files: &[(&str, Option<FileFacts>)]) -> (ClientApp, Arc<FakeFiles>, FakeDesktop) {
    let mut app = app();
    let files = FakeFiles::with(files);
    let desktop = FakeDesktop::default();
    app.link_worker = LinkWorker::inline(files.clone(), Arc::new(desktop.clone()));
    (app, files, desktop)
}

/// The pointer at terminal 1's cell (3, 2), hovering `target` over row 2, columns 2..=10; a file is
/// checked by the worker first.
fn hovering(app: &mut ClientApp, target: LinkTargetView) {
    app.move_to(at(app, 3, 2));
    let (id, _) = one_request(app);
    answer(app, id, Some(link(2, 2, 10, target)));
    app.flush_worker();
    assert!(app.links.hover().is_some(), "hovering");
}

/// A Ctrl+click at terminal 1's cell (`col`, `row`): the press and the release, then the worker's
/// replies are applied.
fn ctrl_click(app: &mut ClientApp, col: u16, row: u16) {
    click_with(app, col, row, Modifiers::CTRL);
}

/// A primary click at terminal 1's cell (`col`, `row`) with `mods` held, then the worker's replies.
fn click_with(app: &mut ClientApp, col: u16, row: u16, mods: Modifiers) {
    let here = at(app, col, row);
    app.press_button_with(here, PointerButton::Primary, mods);
    app.release_with(here, PointerButton::Primary, mods);
    app.flush_worker();
}

/// The mouse reports sent since the last call: (kind, col, row, mods).
fn reports(sent: &[ClientMsg]) -> Vec<(MouseKind, u16, u16, u8)> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Mouse { event, .. } => Some((event.kind, event.col, event.row, event.mods)),
            _ => None,
        })
        .collect()
}

/// The launches sent: (spec, place).
fn launches(sent: &[ClientMsg]) -> Vec<(LaunchSpec, LaunchPlace)> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Launch { spec, place } => Some((spec.clone(), place.clone())),
            _ => None,
        })
        .collect()
}

/// The command a `Launch` for `argv` in terminal 1's folder carries.
fn launch_of<const N: usize>(argv: [&str; N]) -> LaunchSpec {
    let mut want = LaunchSpec::default();
    want.command = argv.map(WireText::cut).into();
    want.cwd = LaunchCwd::FromTerminal(term(1));
    want
}

/// How often the fake desktop was asked for the login shell's editor.
fn login_shell_asks(desktop: &FakeDesktop) -> usize {
    desktop
        .calls()
        .iter()
        .filter(|c| matches!(c, DesktopCall::LoginEditor))
        .count()
}

/// Terminal 1 hovering the text file `path` (set up by `setup`), with no editor set: the desktop
/// opener is the plan, unless the pill says the desktop won't take it.
fn desktop_hover(
    path: &str,
    setup: impl FnOnce(&FakeFiles, &FakeDesktop),
) -> (ClientApp, Arc<FakeFiles>, FakeDesktop) {
    let text = facts(FileKind::Text, "text/plain");
    let (mut app, files, desktop) = app_with(&[(path, Some(text))]);
    app.profiles.home = Some("/home/u".into());
    // Plain text to xdg-mime, opening in a text app the editor table doesn't know, unless the case says
    // otherwise.
    file_type(&desktop, path, "text/plain");
    default_app(&desktop, "text/plain", NOTES);
    setup(&files, &desktop);
    hovering(&mut app, file_target(path, None));
    (app, files, desktop)
}

/// What a hover over a file showed and its Ctrl+click did.
struct Clicked {
    /// The hover's pill.
    pill: PillText,
    /// What the desktop was handed.
    opened: Vec<DesktopCall>,
    /// The notice shown.
    notice: Option<String>,
    /// How often the desktop was asked for the file's type, by the hover's check and the click's.
    type_checks: usize,
}

/// Ctrl+click on `app`'s hover over a file, after its pill was read.
fn click_hover(mut app: ClientApp, desktop: &FakeDesktop) -> Clicked {
    let pill = shown_pill(&app);
    ctrl_click(&mut app, 5, 2);
    Clicked {
        pill,
        opened: opened(desktop),
        notice: app.notice.map(|(text, _)| text),
        type_checks: desktop
            .calls()
            .iter()
            .filter(|c| matches!(c, DesktopCall::FileType(_)))
            .count(),
    }
}

/// Terminal 1 hovering the text file `path` as [`desktop_hover`] sets it up, then a Ctrl+click on it.
fn desktop_click(path: &str, setup: impl FnOnce(&FakeFiles, &FakeDesktop)) -> Clicked {
    let (app, _, desktop) = desktop_hover(path, setup);
    click_hover(app, &desktop)
}

/// The pill the hover shows.
fn shown_pill(app: &ClientApp) -> PillText {
    let hover = app.links.hover().expect("hovering").clone();
    app.hover_pill_text(&hover)
}

/// A desktop text app the editor table doesn't know.
const NOTES: &str = "org.example.notes.desktop";

/// `desktop`'s default app for `mime` is the one with id `id`.
fn default_app(desktop: &FakeDesktop, mime: &str, id: &str) {
    let mut apps = desktop.apps.lock().expect("apps lock");
    apps.retain(|(m, _)| m != mime);
    apps.push((
        mime.into(),
        DesktopApp {
            id: id.into(),
            name: id.into(),
        },
    ));
}

/// `desktop`'s type for `path` is `file_type`.
fn file_type(desktop: &FakeDesktop, path: &str, file_type: &str) {
    let mut types = desktop.file_types.lock().expect("file types lock");
    types.retain(|(p, _)| p != path);
    types.push((path.into(), file_type.into()));
}

/// Sets a case's files and desktop up.
type Setup = dyn Fn(&FakeFiles, &FakeDesktop);
