//! What the end of a frame gives back (#224), through the window's real
//! frames on a headless GPU ([`TestGpu`]): a view the frame did not prepare
//! (a hidden tab's pane, a hidden scratch terminal, the Overview's preview
//! with nothing to preview) gives its instance buffer back, and a view the
//! frame prepared keeps it. A terminal the Overview previews has two views,
//! its pane's and the preview's, and each goes on its own. Each test needs a
//! GPU: `#[ignore]`d, run with `scripts/check-ignored.sh gpu`.

use jetty_protocol::{DecodedCell, OverviewRequest, Style, TerminalId};
use jetty_render::ViewKey;

use super::ClientApp;
use super::overview_tests::{jetty_view, select_term};
use super::tab_bar_tests::two_tabs;
use super::test_gpu::{TestGpu, view_bytes};
use super::test_support::{AREA, tabs, term, term_view, with_scratch};

/// One 80 × 24 view's instance buffer: 13,445 slots plus an eighth, of 40
/// bytes each.
const ONE_80X24: u64 = 605_000;

/// The bytes of `t`'s pane view, from the size of its grid.
fn pane_bytes(app: &ClientApp, t: TerminalId) -> u64 {
    let g = &app.mirror.term(t).expect("the terminal's screen").grid;
    view_bytes(g.cols(), g.rows())
}

/// The bytes of the Overview's preview, from the size of the grid the
/// window copies for it.
fn preview_bytes(app: &mut ClientApp) -> u64 {
    let area = app.mirror.area();
    let (_, grid) = app
        .overview_layout(AREA, area)
        .expect("the Overview is open");
    let g = app.preview_grid(grid).expect("a previewed screen");
    view_bytes(g.cols(), g.rows())
}

/// [`two_tabs`]'s workspace with tab `active` shown, as the server's view
/// after a tab switch.
fn show_tab(app: &mut ClientApp, active: u32) {
    app.show(tabs(&[(1, 1), (2, 2)], active));
}

#[test]
#[ignore = "needs a GPU"]
fn a_hidden_tab_holds_no_instance_bytes() {
    let gpu = TestGpu::new();
    let mut app = two_tabs();
    assert_eq!(pane_bytes(&app, term(1)), ONE_80X24);
    app.gpu_frame(&gpu);
    assert_eq!(gpu.held_bytes(), ONE_80X24, "tab 1's pane");

    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);
    assert_eq!(
        gpu.held_bytes(),
        ONE_80X24,
        "tab 2's pane alone: tab 1's, hidden, gave its buffer back"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn a_tab_shown_again_draws_its_rows() {
    let gpu = TestGpu::new();
    let mut app = two_tabs();
    // A full block in terminal 1's first cell.
    app.mirror
        .term_mut(term(1))
        .expect("terminal 1")
        .grid
        .row_mut(0)[0] = DecodedCell {
        text: "\u{2588}".to_owned(),
        style: Style::default(),
        wide_spacer: false,
    };
    app.gpu_frame(&gpu);
    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);

    show_tab(&mut app, 0);
    app.gpu_frame(&gpu);
    assert_eq!(
        gpu.held_bytes(),
        ONE_80X24,
        "tab 1's pane, built again; tab 2's, hidden, gave its buffer back"
    );
    let (cw, ch) = gpu.cell_size();
    let px = gpu.paint(ViewKey::Terminal(term(1)), app.pane_rects(term(1)).0);
    // The pixel at the middle of row 0's cell `col`: positive, inside the
    // texture.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let at = |col: f32| px[(ch * 0.5) as usize][(cw * (col + 0.5)) as usize];
    let bg = jetty_config::Settings::default().colors.background;
    assert_eq!(
        at(2.0)[..3],
        [bg.0, bg.1, bg.2],
        "an empty cell shows the background"
    );
    assert_ne!(at(0.0)[..3], [bg.0, bg.1, bg.2], "the block is drawn");
}

#[test]
#[ignore = "needs a GPU"]
fn the_overview_keeps_the_shown_panes_and_its_preview_apart() {
    let gpu = TestGpu::new();
    let mut app = two_tabs();
    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);
    // Back to tab 1, with the Overview open over it, previewing terminal 2,
    // whose tab is now hidden.
    show_tab(&mut app, 0);
    app.open_overview(OverviewRequest::Show);
    let view = jetty_view(&app);
    app.overview_view(view);
    select_term(&mut app, term(2));
    // egui lays the sheet out in the first frame.
    for _ in 0..2 {
        app.gpu_frame(&gpu);
    }
    let shown = pane_bytes(&app, term(1));
    let preview = preview_bytes(&mut app);
    assert_eq!(
        gpu.held_bytes(),
        shown + preview,
        "tab 1's pane and the preview of terminal 2; terminal 2's pane, hidden, gave its buffer back"
    );

    // The preview of terminal 1, which tab 1 shows: one terminal, two views.
    select_term(&mut app, term(1));
    app.gpu_frame(&gpu);
    let preview = preview_bytes(&mut app);
    assert_eq!(
        gpu.held_bytes(),
        shown + preview,
        "terminal 1's pane and its preview"
    );

    // Nothing to preview: the preview gives its buffer back, and the pane of
    // the terminal it showed keeps its own.
    app.overview.as_mut().expect("open").set_query("zzz");
    app.gpu_frame(&gpu);
    assert_eq!(app.previewed(), None);
    assert_eq!(gpu.held_bytes(), shown, "terminal 1's pane alone");
}

#[test]
#[ignore = "needs a GPU"]
fn a_hidden_scratch_terminal_holds_no_instance_bytes() {
    let gpu = TestGpu::new();
    let mut app = ClientApp::for_test();
    let ws = with_scratch(tabs(&[(1, 1)], 0), term(3));
    app.show(ws.clone());
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(3), term_view(80, 24, 0, 0));
    app.gpu_frame(&gpu);
    let tab = pane_bytes(&app, term(1));
    assert_eq!(
        gpu.held_bytes(),
        tab + pane_bytes(&app, term(3)),
        "the tab's pane and the scratch terminal's"
    );

    let mut hidden = ws;
    hidden.scratch.as_mut().expect("a scratch terminal").shown = false;
    app.show(hidden);
    app.gpu_frame(&gpu);
    assert!(
        app.mirror.term(term(3)).is_some(),
        "the window keeps the hidden scratch terminal's screen"
    );
    assert_eq!(
        gpu.held_bytes(),
        tab,
        "the tab's pane alone: the scratch terminal, hidden, gave its buffer back"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn a_tab_moved_to_another_window_leaves_no_view_here() {
    let gpu = TestGpu::new();
    let mut app = two_tabs();
    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);
    assert_eq!(gpu.held_bytes(), ONE_80X24, "tab 2's pane");

    // Tab 2 went to another window: this window's view no longer has it,
    // and shows tab 1.
    app.show(tabs(&[(1, 1)], 0));
    app.gpu_frame(&gpu);
    assert!(app.mirror.term(term(2)).is_none());
    assert_eq!(gpu.held_bytes(), ONE_80X24, "tab 1's pane alone");
}
