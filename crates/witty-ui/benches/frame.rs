//! Whole headless window frames (`frame/*`): one egui pass in which the window's own `logic_frame` then `ui_frame`
//! run, as eframe runs them, through the frame the tests run (`ClientApp::headless_frame`). There is no render state,
//! so the panes' renderer steps (`prepare`, timed by `witty-render`'s benches) are left out, and so is what eframe does
//! with the frame's output after the pass: tessellating its shapes (`ctx.tessellate`, which grows with what is drawn,
//! such as an open drop-down's rows) and painting. The rest of a frame is in: draining the server's messages, the
//! chrome, the panels, the Overview, the dialogs and the frame's acknowledgements. The window has the chrome's fonts
//! and style and a 1280 × 800 point screen at one pixel per point.
//! It loads the system's fonts (for characters the chrome's fonts lack) as a window does, on a background thread;
//! each window's setup waits for them (`headless_wait_for_system_fonts`, failing the bench after 30 s) before its
//! first frame, so every frame, warm-up and timed, runs with them given to egui, as a window settles.
//!
//! - `chrome_1_tab`, `chrome_50_tabs`: an idle frame of a workspace with 1 or 50 one-terminal tabs.
//! - `overview_empty`, `overview_500_rows`: an idle frame with the Overview open over a view of no terminal, or of 500
//!   terminals (10 workspaces of 50 tabs, every terminal working, so none hides under the folded Quiet section).
//! - `activity_empty`, `activity_500_entries`: an idle frame with a terminal's activity panel open and no entry, or
//!   500 (`witty_core::MAX_ENTRIES`).
//! - `activity_1mib_new_width`: an activity panel whose one entry is expanded with a 1 MiB output (the wire's cap),
//!   while its edge is dragged: each frame moves the pointer, so the panel's width differs from the last frame's and
//!   the output's text in view is laid out again.
//! - `font_dropdown_closed`, `font_dropdown_open`: an idle frame of the settings dialog with the "Emoji font"
//!   drop-down closed or open, listing this machine's installed families (`FontFamilies::installed`, the list a window
//!   reads from its atlas; "Emoji font" lists every family, the "Font" drop-down only the monospaced ones).
//! - `apply_one_update`: a frame that applies one screen update (one changed row of a screen the pane's size) and
//!   acknowledges it (`frame_done`'s `seqs`).
//!
//! The setup, the input given to a frame and the checks of what it drew run outside the timed region; each timed
//! iteration is one `headless_frame` call (its output is dropped untimed). A scenario whose precondition does not
//! hold (the drop-down not open, the rows not there, the width not changed) fails the bench, saying which. Each id's
//! setup runs once, when the id first runs, and reads this machine's fonts: its window's system font scan (above),
//! and for the drop-down ids also the family list (`FontFamilies::installed`, a second read from disk, once per id).
//! With no installed family that lacks a monospaced face, those ids fail.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]
// Benchmarks fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use criterion::measurement::WallTime;
use criterion::{Bencher, BenchmarkGroup, Criterion, criterion_group, criterion_main};
use egui::{Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, pos2};
use witty_config::{ConfigError, FileRead, SettingEdit, Settings};
use witty_core::{ClientState, ClientStateStore, StoreError};
use witty_platform::{Desktop, DesktopApp, NoMountTable, OnOpenerFailure};
use witty_preview::{FileFacts, FileHead, FileReader, PreviewError};
use witty_protocol::{
    ActivityEntryView, ClientMsg, EntryStateView, LayoutNode, OverviewRequest, OverviewTab,
    OverviewTerminal, OverviewView, OverviewWorkspace, Pos, RowBuilder, ScreenView, ServerMsg,
    StatusView, Style, TabId, TabView, TermUpdate, TerminalId, TerminalView, WireName, WirePath,
    WireText, WireVec, WorkspaceId, WorkspaceView,
};
use witty_render::FontFamilies;
use witty_ui::{ClientApp, Command, HeadlessPorts, Peer, SettingsPort};

/// The window: `native_options`' first size.
const SCREEN: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1280.0, 800.0));
/// One frame of a 60 Hz display, in seconds.
const FRAME_S: f64 = 1.0 / 60.0;
/// The cell size in pixels: a 14 px monospace font's, near enough (no renderer measures it here).
const CELL_PX: (f32, f32) = (8.0, 17.0);
/// How long a window's setup waits for the system font scan before failing the bench.
const FONT_SCAN_LIMIT: Duration = Duration::from_secs(30);
/// The tabs of `chrome_50_tabs`.
const MANY_TABS: u64 = 50;
/// The Overview rows of `overview_500_rows`, as workspaces of tabs.
const OVERVIEW_WORKSPACES: u64 = 10;
const OVERVIEW_TABS: u64 = 50;
/// The activity entries of `activity_500_entries`.
const ENTRIES: u64 = 500;
/// The output of `activity_1mib_new_width`: the wire's cap.
const OUTPUT_BYTES: usize = witty_protocol::MAX_ACTIVITY_OUTPUT;

/// A settings port that keeps nothing and reads nothing.
struct NoFile;

impl SettingsPort for NoFile {
    fn discover(&self, _installed: witty_config::Installed) {}
    fn save(&self, _edits: Vec<SettingEdit>) {}
    fn save_now(&self, _edits: Vec<SettingEdit>) -> bool {
        true
    }
    fn try_read(&self) -> Option<FileRead> {
        None
    }
    fn is_pending(&self, _key: &str) -> bool {
        false
    }
    fn take_errors(&self) -> Vec<ConfigError> {
        Vec::new()
    }
    fn set_wake(&self, _wake: Box<dyn Fn() + Send + Sync>) {}
    fn is_running(&self) -> bool {
        true
    }
}

/// A file reader that knows no file.
struct NoFiles;

impl FileReader for NoFiles {
    fn facts(&self, _path: &Path) -> Result<Option<FileFacts>, PreviewError> {
        Ok(None)
    }
    fn head(&self, _path: &Path) -> Result<Option<FileHead>, PreviewError> {
        Ok(None)
    }
}

/// A desktop that opens nothing and knows no application.
struct NoDesktop;

impl Desktop for NoDesktop {
    fn open_url(&self, _url: &str, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }
    fn open_path(&self, _path: &Path, _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }
    fn spawn_detached(&self, _argv: &[String], _failed: OnOpenerFailure) -> io::Result<()> {
        Ok(())
    }
    fn default_app(&self, _mime: &str) -> Option<DesktopApp> {
        None
    }
    fn file_type(&self, _path: &Path) -> Option<String> {
        None
    }
}

/// A client state store that keeps nothing.
struct NoStore;

impl ClientStateStore for NoStore {
    fn load(&self) -> Result<ClientState, StoreError> {
        Ok(ClientState::default())
    }
    fn save(&self, _state: &ClientState) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A headless window, the server's end of its connection and egui's clock.
struct Window {
    app: ClientApp,
    peer: Peer,
    ctx: egui::Context,
    /// egui's clock, in seconds since `epoch`.
    time: f64,
    /// The start of egui's clock: a frame's time (`now`) is `epoch` plus `time`, never the wall clock.
    epoch: Instant,
    /// The last update sequence number delivered.
    seq: u64,
    /// The size terminal 1's pane last asked for (`Resize`).
    pane: Option<(u16, u16)>,
}

impl Window {
    /// A window showing a workspace of `tabs` one-terminal tabs (terminal `n` in tab `n`, the first shown), each
    /// terminal with an 80 × 24 screen, after a few idle frames.
    fn new(tabs: u64) -> Self {
        let ctx = egui::Context::default();
        let (mut app, peer) = ClientApp::headless(
            ctx.clone(),
            HeadlessPorts {
                settings: Settings::default(),
                settings_port: Box::new(NoFile),
                files: Arc::new(NoFiles),
                mounts: Arc::new(NoMountTable),
                desktop: Arc::new(NoDesktop),
                client_state_store: Arc::new(NoStore),
                cell_px: CELL_PX,
            },
        );
        // As a window does, the window loads the system's fonts; setup waits for them (and panics past the limit),
        // so no timed frame (nor warm-up) gives them to egui and rebuilds its font atlas.
        app.headless_wait_for_system_fonts(FONT_SCAN_LIMIT);
        let mut w = Self {
            app,
            peer,
            ctx,
            time: 0.0,
            epoch: Instant::now(),
            seq: 0,
            pane: None,
        };
        w.peer.deliver(ServerMsg::Workspace(workspace(tabs)));
        for n in 1..=tabs {
            let u = w.full_update(n, 80, 24);
            w.peer.deliver(ServerMsg::TermUpdate(u));
        }
        let seq = w.seq;
        w.settle_acknowledging(seq);
        w
    }

    /// The next frame's input, `events` a frame after the last, and its time (`now`) on egui's clock.
    fn input(&mut self, events: Vec<Event>) -> (RawInput, Instant) {
        self.time += FRAME_S;
        let input = RawInput {
            screen_rect: Some(SCREEN),
            time: Some(self.time),
            focused: true,
            events,
            ..RawInput::default()
        };
        (input, self.epoch + Duration::from_secs_f64(self.time))
    }

    /// One frame of `events`, untimed.
    fn frame(&mut self, events: Vec<Event>) -> FullOutput {
        let (input, now) = self.input(events);
        self.app.headless_frame(input, now)
    }

    /// A few idle frames (a new dialog or panel takes some to size itself), dropping what the window sent but the
    /// size terminal 1's pane asked for.
    fn settle(&mut self) -> FullOutput {
        let mut out = FullOutput::default();
        for _ in 0..8 {
            out = self.frame(Vec::new());
        }
        let sent = self.peer.sent();
        self.take_pane(sent);
        out
    }

    /// [`Self::settle`], failing the bench unless the window acknowledged update `seq`: an update the connection
    /// refuses (the server's checks, as `Peer::deliver` runs them) ends it silently, and later frames would time a
    /// window cut off from its server.
    fn settle_acknowledging(&mut self, seq: u64) -> FullOutput {
        let mut out = FullOutput::default();
        let mut sent = Vec::new();
        for _ in 0..8 {
            out = self.frame(Vec::new());
            sent.extend(self.peer.sent());
        }
        assert!(
            sent.iter()
                .any(|m| matches!(m, ClientMsg::FrameDone { seq: s, .. } if *s == seq)),
            "the window did not acknowledge update {seq}: was the connection ended? It sent {sent:?}"
        );
        self.take_pane(sent);
        out
    }

    /// Keeps the size terminal 1's pane last asked for among `sent`.
    fn take_pane(&mut self, sent: Vec<ClientMsg>) {
        for m in sent {
            if let ClientMsg::Resize {
                term, cols, rows, ..
            } = m
                && term == TerminalId::from(1)
            {
                self.pane = Some((cols, rows));
            }
        }
    }

    /// A primary click at `pos`: the pointer moves there, then a press and, a frame later, a release.
    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![button(pos, true)]);
        self.frame(vec![button(pos, false)]);
    }

    /// A full update of terminal `term`: `cols` × `rows` of text, with the next sequence number.
    fn full_update(&mut self, term: u64, cols: u16, rows: u16) -> TermUpdate {
        self.seq += 1;
        let mut b = RowBuilder::new();
        let mut u = TermUpdate::default();
        u.term = TerminalId::from(term);
        u.seq = self.seq;
        u.cols = cols;
        u.rows = rows;
        u.full = true;
        u.changed = (0..rows).map(|r| text_row(&mut b, r, cols, r)).collect();
        u.row_starts = Some((0..rows).map(|r| line_start(u64::from(r))).collect());
        u
    }

    /// An update of terminal `term` (`cols` × `rows`) that changes one row, with the next sequence number.
    fn one_row_update(&mut self, term: u64, cols: u16, rows: u16) -> TermUpdate {
        self.seq += 1;
        let mut b = RowBuilder::new();
        let mut u = TermUpdate::default();
        u.term = TerminalId::from(term);
        u.seq = self.seq;
        u.cols = cols;
        u.rows = rows;
        let row = rows - 1;
        let salt = u16::try_from(self.seq % 26).unwrap();
        u.changed = vec![text_row(&mut b, row, cols, salt)];
        // Its row starts did not change, so it carries none, as the session sends it (#468).
        u.row_starts = None;
        u.cursor.row = row;
        u
    }
}

/// A primary button event at `pos`.
fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

/// The position of the first cell of logical line `line`.
fn line_start(line: u64) -> Pos {
    Pos::new(ScreenView::Primary, line, 0)
}

/// Row `row` of `cols` cells of shell-like text, shifted by `salt`.
fn text_row(b: &mut RowBuilder, row: u16, cols: u16, salt: u16) -> witty_protocol::EncodedRow {
    const TEXT: &[u8] =
        b"$ cargo build --release -p witty-ui   Compiling witty-ui v0.1.0 (/src/witty) ";
    for col in 0..cols {
        let i = usize::from(col.wrapping_add(salt)) % TEXT.len();
        b.push_cell(char::from(TEXT[i]), &[], Style::default());
    }
    b.finish(row)
}

/// A workspace of `tabs` one-terminal tabs, the first shown.
fn workspace(tabs: u64) -> WorkspaceView {
    let mut ws = WorkspaceView::default();
    ws.id = WorkspaceId::from(1);
    ws.name = WireName::cut("bench");
    for n in 1..=tabs {
        let mut tab = TabView::default();
        tab.id = TabId::from(n);
        tab.title = WireName::cut(tab_title(n));
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(TerminalId::from(n))].into(),
            },
            focused: TerminalId::from(n),
        };
        ws.tabs.try_push(tab).expect("within the cap");
        let mut t = TerminalView::default();
        t.id = TerminalId::from(n);
        ws.terminals.try_push(t).expect("within the cap");
    }
    ws.active_tab = 0;
    ws
}

/// Tab `n`'s title.
fn tab_title(n: u64) -> String {
    format!("~/src/project-{n:02}: cargo test")
}

/// Every drawn text, nested shape lists flattened, with its rect on screen.
fn texts(out: &FullOutput) -> Vec<(&str, Rect)> {
    fn walk<'a>(s: &'a Shape, all: &mut Vec<(&'a str, Rect)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, all)),
            Shape::Text(t) => all.push((t.galley.text(), t.galley.rect.translate(t.pos.to_vec2()))),
            _ => {}
        }
    }
    let mut all = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut all);
    }
    all
}

/// The rect of the drawn text `text`; fails the bench, naming `what`, when it is not drawn.
fn drawn(out: &FullOutput, text: &str, what: &str) -> Rect {
    let all = texts(out);
    all.iter().find(|(t, _)| *t == text).map_or_else(
        || {
            let some: Vec<&str> = all.iter().take(60).map(|(t, _)| *t).collect();
            panic!("{what}: {text:?} is not drawn; drawn: {some:?}")
        },
        |(_, r)| *r,
    )
}

/// Times `frames` whole frames: `before` makes each frame's events (untimed), `check` reads each output (untimed).
fn time_frames(
    b: &mut Bencher<'_>,
    w: &mut Window,
    mut before: impl FnMut(&mut Window) -> Vec<Event>,
    mut check: impl FnMut(&mut Window, &FullOutput),
) {
    b.iter_custom(|iters| {
        let mut total = Duration::ZERO;
        for _ in 0..iters {
            let events = before(w);
            let (input, now) = w.input(events);
            let start = Instant::now();
            let out = w.app.headless_frame(input, now);
            total += start.elapsed();
            check(w, &out);
            w.peer.sent();
        }
        total
    });
}

/// An idle frame, checked by `check`.
fn idle(b: &mut Bencher<'_>, w: &mut Window, check: impl FnMut(&mut Window, &FullOutput)) {
    time_frames(b, w, |_| Vec::new(), check);
}

/// `chrome_*`: a window of `tabs` tabs; every tab's title is drawn.
fn chrome(tabs: u64) -> Window {
    let mut w = Window::new(tabs);
    let out = w.settle();
    for n in 1..=tabs {
        drawn(&out, &tab_title(n), "the tab bar");
    }
    w
}

/// The Overview's view of `workspaces` × `tabs` terminals, every one working.
fn overview_view(workspaces: u64, tabs: u64) -> OverviewView {
    let mut view = OverviewView::default();
    for ws in 0..workspaces {
        let mut w = OverviewWorkspace::default();
        w.id = WorkspaceId::from(100 + ws);
        w.name = WireName::cut(format!("workspace {ws}"));
        for t in 0..tabs {
            let n = 1000 + ws * tabs + t;
            let mut term = OverviewTerminal::default();
            term.view.id = TerminalId::from(n);
            term.view.status = StatusView::Working;
            term.view.title = WireName::cut(format!("cargo test -p crate-{t}"));
            term.view.cwd = WirePath::new(format!("/home/user/src/project-{ws}/crate-{t}"));
            let mut tab = OverviewTab::default();
            tab.id = TabId::from(n);
            tab.title = term.view.title.clone();
            tab.status = StatusView::Working;
            tab.terminals.try_push(term).expect("within the cap");
            w.tabs.try_push(tab).expect("within the cap");
        }
        view.workspaces.try_push(w).expect("within the cap");
    }
    view
}

/// `overview_*`: the Overview open over a view of `workspaces` × `tabs` terminals. With rows, the Working section's
/// heading counts all of them.
fn overview(workspaces: u64, tabs: u64) -> Window {
    let mut w = Window::new(1);
    w.peer
        .deliver(ServerMsg::OverviewRequest(OverviewRequest::Show));
    w.peer
        .deliver(ServerMsg::Overview(overview_view(workspaces, tabs)));
    let out = w.settle();
    let rows = workspaces * tabs;
    if rows == 0 {
        assert!(
            !texts(&out).iter().any(|(t, _)| *t == "Working"),
            "the empty Overview shows a Working section"
        );
        drawn(&out, "Search terminals", "the Overview's search box");
    } else {
        let heading = drawn(&out, "Working", "the Overview's Working section");
        let count = rows.to_string();
        assert!(
            texts(&out)
                .iter()
                .any(|(t, r)| *t == count && (r.center().y - heading.center().y).abs() < 4.0),
            "the Working section does not count {rows} terminals"
        );
    }
    w
}

/// Activity entry `id`, passed, with `output` bytes of output.
fn entry(id: u64, output: u32) -> ActivityEntryView {
    let mut e = ActivityEntryView::default();
    e.id = id;
    e.command = WireText::cut(format!("cargo test -p witty-ui --lib app::case_{id}"));
    e.state = EntryStateView::Passed;
    e.started_unix_ms = Some(1_765_000_000_000 + id * 1000);
    e.duration_ms = Some(1234);
    e.output_bytes = output;
    e
}

/// A window whose terminal 1 (no agent) has its activity panel open, holding `entries`.
fn panel(entries: Vec<ActivityEntryView>) -> (Window, FullOutput) {
    let mut w = Window::new(1);
    w.app
        .headless_run(Command::ToggleActivityPanel(TerminalId::from(1)));
    w.peer.deliver(ServerMsg::Activity {
        term: TerminalId::from(1),
        reset: true,
        entries: WireVec::try_new(entries).expect("within the cap"),
    });
    let out = w.settle();
    drawn(&out, "Agent activity", "the activity panel");
    (w, out)
}

/// `activity_empty`, `activity_500_entries`: the panel open with `n` entries; the newest is drawn (the rows follow
/// the bottom).
fn activity(n: u64) -> Window {
    assert!(
        usize::try_from(n).unwrap() <= witty_core::MAX_ENTRIES,
        "{n} entries: the client keeps {}",
        witty_core::MAX_ENTRIES
    );
    let (w, out) = panel((1..=n).map(|id| entry(id, 0)).collect());
    if n == 0 {
        drawn(&out, "No commands yet.", "the empty activity panel");
    } else {
        drawn(
            &out,
            entry(n, 0).command.as_str(),
            "the newest activity row",
        );
    }
    w
}

/// 1 MiB of build output: lines of 20 to 160 characters.
fn output_text() -> String {
    let mut s = String::with_capacity(OUTPUT_BYTES);
    let mut n = 0usize;
    loop {
        let line = format!(
            "   Compiling crate-{n} v0.{}.0 (/home/user/src/project/crates/crate-{n}) {}\n",
            n % 7,
            "warning: unused ".repeat(n % 6)
        );
        if s.len() + line.len() > OUTPUT_BYTES {
            break;
        }
        s.push_str(&line);
        n += 1;
    }
    while s.len() < OUTPUT_BYTES {
        s.push('.');
    }
    s
}

/// The wrap width of the drawn 1 MiB output (of its text in view, whose lines each start a build step); fails the
/// bench when it is not drawn.
fn output_width(out: &FullOutput) -> f32 {
    fn walk(s: &Shape) -> Option<f32> {
        match s {
            Shape::Vec(v) => v.iter().find_map(walk),
            Shape::Text(t) if t.galley.text().starts_with("   Compiling crate-") => {
                Some(t.galley.job.wrap.max_width)
            }
            _ => None,
        }
    }
    out.shapes
        .iter()
        .find_map(|c| walk(&c.shape))
        .expect("the 1 MiB output is drawn")
}

/// `activity_1mib_new_width`: one entry expanded with a 1 MiB output, the panel's edge pressed and moved to drag step
/// 1 (`sweep`). Returns the window, the edge's x and its y, and the output's width as last drawn. A frame draws the
/// width its pointer move made in the frame before (the move is handled after the panel is drawn), so in a drag
/// every frame lays the output out at a new width, one frame late.
fn activity_output() -> (Window, f32, f32, f32) {
    let (mut w, out) = panel(vec![entry(1, u32::try_from(OUTPUT_BYTES).unwrap())]);
    let row = drawn(&out, entry(1, 0).command.as_str(), "the activity row");
    w.click(row.center());
    let asked = w.peer.sent();
    assert!(
        asked
            .iter()
            .any(|m| matches!(m, ClientMsg::ActivityOutput { entry: 1, .. })),
        "the click asked for no output: {asked:?}"
    );
    w.peer.deliver(ServerMsg::ActivityOutput {
        term: TerminalId::from(1),
        entry: 1,
        text: WireText::try_new(output_text()).expect("within the cap"),
        truncated: false,
    });
    let out = w.settle();
    output_width(&out);
    // The panel is on the right: its left edge is the header's left less the panel's padding (6 points).
    let header = drawn(&out, "Agent activity", "the activity panel");
    let edge = header.left() - 6.0;
    let y = SCREEN.center().y;
    w.frame(vec![Event::PointerMoved(pos2(edge, y))]);
    w.frame(vec![button(pos2(edge, y), true)]);
    let out = w.frame(vec![Event::PointerMoved(pos2(sweep(edge, 1), y))]);
    let width = output_width(&out);
    (w, edge, y, width)
}

/// The x of drag step `i`: a sweep of 60 positions, 2.5 points apart, in from `edge` and back out, so each differs
/// from the last. Inward: the panel starts as wide as the pane's least grid lets it be.
fn sweep(edge: f32, i: u64) -> f32 {
    const STEPS: u64 = 60;
    let k = i % (2 * STEPS);
    let off = if k < STEPS { k } else { 2 * STEPS - k };
    #[allow(clippy::cast_precision_loss)]
    let off = off as f32;
    edge + 2.5 * off
}

/// `font_dropdown_*`: the settings dialog open with this machine's font families, and the "Emoji font" drop-down
/// (every family) opened when `open`. Open, a family no monospaced face has is drawn.
fn fonts(open: bool) -> Window {
    let families = FontFamilies::installed();
    let only_all: Vec<&String> = families
        .all
        .iter()
        .filter(|f| !families.monospace.contains(f))
        .collect();
    assert!(
        !only_all.is_empty(),
        "needs installed fonts: no family without a monospaced face is installed"
    );
    let mut w = Window::new(1);
    w.app.headless_run(Command::OpenSettings);
    assert!(
        w.app.headless_font_families(families.clone()),
        "the settings dialog is not open"
    );
    let out = w.settle();
    let label = drawn(&out, "Emoji font", "the settings dialog's Appearance page");
    if open {
        // The drop-down shows its value in the control column, on the label's line.
        let shown = texts(&out)
            .into_iter()
            .filter(|(_, r)| {
                r.left() > label.right() + 100.0 && (r.center().y - label.center().y).abs() < 8.0
            })
            .map(|(_, r)| r)
            .next()
            .expect("the Emoji font drop-down is drawn");
        w.click(shown.center());
    }
    let out = w.settle();
    assert_eq!(
        egui::Popup::is_any_open(&w.ctx),
        open,
        "the drop-down is not as the case needs"
    );
    if open {
        let drawn_texts = texts(&out);
        assert!(
            only_all
                .iter()
                .any(|f| drawn_texts.iter().any(|(t, _)| t == f)),
            "the open drop-down lists no family of the Emoji font's list"
        );
    }
    w
}

/// `apply_one_update`: terminal 1's screen at its pane's size (the `Resize` the window sent), after which each frame
/// applies one update changing one row and acknowledges it.
fn update_window() -> (Window, u16, u16) {
    let mut w = Window::new(1);
    let (cols, rows) = w.pane.expect("the pane asked for its size");
    let u = w.full_update(1, cols, rows);
    w.peer.deliver(ServerMsg::TermUpdate(u));
    let seq = w.seq;
    w.settle_acknowledging(seq);
    (w, cols, rows)
}

/// `activity_1mib_new_width`: each frame lays out the output's text in view at a new width.
fn drag(group: &mut BenchmarkGroup<'_, WallTime>) {
    let mut win = None;
    // The drag's step, kept across criterion's calls so no frame repeats the width before it.
    let mut step = 1u64;
    // The group's 3 s: the ids before this one set their own.
    group.measurement_time(Duration::from_secs(3));
    group.bench_function("activity_1mib_new_width", |b| {
        let (w, edge, y, last) = win.get_or_insert_with(activity_output);
        let (edge, y) = (*edge, *y);
        time_frames(
            b,
            w,
            |_| {
                step += 1;
                vec![Event::PointerMoved(pos2(sweep(edge, step), y))]
            },
            |_, out| {
                let width = output_width(out);
                assert!(
                    (width - *last).abs() > f32::EPSILON,
                    "the output was laid out at the width of the frame before ({width})"
                );
                *last = width;
            },
        );
    });
}

/// `apply_one_update`.
fn apply_one_update(group: &mut BenchmarkGroup<'_, WallTime>) {
    let mut win = None;
    group.measurement_time(Duration::from_secs(3));
    group.bench_function("apply_one_update", |b| {
        let (w, cols, rows) = win.get_or_insert_with(update_window);
        let (cols, rows) = (*cols, *rows);
        time_frames(
            b,
            w,
            |w| {
                let u = w.one_row_update(1, cols, rows);
                w.peer.deliver(ServerMsg::TermUpdate(u));
                Vec::new()
            },
            |w, _| {
                let seq = w.seq;
                let sent = w.peer.sent();
                assert!(
                    sent.iter()
                        .any(|m| matches!(m, ClientMsg::FrameDone { seq: s, .. } if *s == seq)),
                    "the frame did not acknowledge update {seq}: {sent:?}"
                );
            },
        );
    });
}

fn frame(c: &mut Criterion) {
    let mut group = c.benchmark_group("frame");
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(3));
    // An id's measurement time fits its samples at the frame times a loaded machine (load 91) gave: 100 linear samples
    // are 5050 frames, so a 2 ms frame needs about 10 s. Criterion then never cuts its samples short.
    // Each id builds its window the first time criterion runs it, so a filtered run builds only its own.
    for (id, tabs) in [("chrome_1_tab", 1), ("chrome_50_tabs", MANY_TABS)] {
        let mut win = None;
        group.bench_function(id, |b| {
            let w = win.get_or_insert_with(|| chrome(tabs));
            idle(b, w, |_, _| {});
        });
    }
    for (id, workspaces) in [
        ("overview_empty", 0),
        ("overview_500_rows", OVERVIEW_WORKSPACES),
    ] {
        let mut win = None;
        group.bench_function(id, |b| {
            let w = win.get_or_insert_with(|| overview(workspaces, OVERVIEW_TABS));
            idle(b, w, |_, _| {});
        });
    }
    for (id, n, secs) in [
        ("activity_empty", 0, 3),
        ("activity_500_entries", ENTRIES, 12),
    ] {
        let mut win = None;
        group.measurement_time(Duration::from_secs(secs));
        group.bench_function(id, |b| {
            let w = win.get_or_insert_with(|| activity(n));
            idle(b, w, |_, _| {});
        });
    }
    drag(&mut group);
    for (id, open, secs) in [
        ("font_dropdown_closed", false, 5),
        ("font_dropdown_open", true, 15),
    ] {
        let mut win = None;
        group.measurement_time(Duration::from_secs(secs));
        group.bench_function(id, |b| {
            let w = win.get_or_insert_with(|| fonts(open));
            idle(b, w, |w, _| {
                assert_eq!(
                    egui::Popup::is_any_open(&w.ctx),
                    open,
                    "the drop-down changed"
                );
            });
        });
    }
    apply_one_update(&mut group);
    group.finish();
}

criterion_group!(benches, frame);
criterion_main!(benches);
