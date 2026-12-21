//! What the end of a frame gives back (#224), through the window's real
//! frames on a headless GPU ([`TestGpu`]): a view the frame did not prepare
//! (a hidden tab's pane, a hidden scratch terminal, the Overview's preview
//! with nothing to preview) gives its instance buffer back, and a view the
//! frame prepared keeps it. A terminal the Overview previews has two views,
//! its pane's and the preview's, and each goes on its own. Each test needs a
//! GPU: `#[ignore]`d, run with `scripts/check-ignored.sh gpu`.
//!
//! Bytes are measured, not derived from `witty-render`'s sizing: a view's
//! bytes are what the window holds after a frame that prepared it alone, and
//! the panes of each test have grids of one size ([`same_size`]), so each
//! pane's view holds that many.
//!
//! `paint` holds where those frames paint the panes.

mod paint;

use witty_protocol::{DecodedCell, OverviewRequest, Style, TerminalId};
use witty_render::ViewKey;

use super::ClientApp;
use super::overview_tests::{select_term, witty_view};
use super::tab_bar_tests::two_tabs;
use super::test_gpu::TestGpu;
use super::test_support::{AREA, tabs, term, term_view, with_scratch};

/// `t`'s grid size.
fn grid_size(app: &ClientApp, t: TerminalId) -> (u16, u16) {
    let g = &app.mirror.term(t).expect("the terminal's screen").grid;
    (g.cols(), g.rows())
}

/// Asserts that the grids of `terms` are of one size, so their views hold
/// the same bytes.
fn same_size(app: &ClientApp, terms: &[TerminalId]) {
    let first = grid_size(app, terms[0]);
    for &t in terms {
        assert_eq!(grid_size(app, t), first, "{t:?}'s grid");
    }
}

/// The size of the grid the window copies for the Overview's preview.
fn preview_size(app: &mut ClientApp) -> (u16, u16) {
    let area = app.mirror.area();
    let (_, grid) = app
        .overview_layout(AREA, area)
        .expect("the Overview is open");
    let g = app.preview_grid(grid).expect("a previewed screen");
    (g.cols(), g.rows())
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
    same_size(&app, &[term(1), term(2)]);
    app.gpu_frame(&gpu);
    let one = gpu.held_bytes();
    assert!(one > 0, "tab 1's pane holds a buffer");

    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);
    assert_eq!(
        gpu.held_bytes(),
        one,
        "tab 2's pane alone: tab 1's, hidden, gave its buffer back"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn a_tab_shown_again_draws_its_rows() {
    let gpu = TestGpu::new();
    let mut app = two_tabs();
    same_size(&app, &[term(1), term(2)]);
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
    let one = gpu.held_bytes();
    assert!(one > 0, "tab 1's pane holds a buffer");
    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);

    show_tab(&mut app, 0);
    app.gpu_frame(&gpu);
    assert_eq!(
        gpu.held_bytes(),
        one,
        "tab 1's pane, built again; tab 2's, hidden, gave its buffer back"
    );
    let (cw, ch) = gpu.cell_size();
    let px = gpu.paint(ViewKey::Terminal(term(1)), app.pane_rects(term(1)).0);
    // The pixel at the middle of row 0's cell `col`: positive, inside the
    // texture.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let at = |col: f32| px[(ch * 0.5) as usize][(cw * (col + 0.5)) as usize];
    let bg = witty_config::Settings::default().colors.background;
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
    same_size(&app, &[term(1), term(2)]);
    app.gpu_frame(&gpu);
    // Terminal 1's pane alone; terminal 2's holds the same.
    let pane = gpu.held_bytes();
    assert!(pane > 0, "tab 1's pane holds a buffer");

    // The Overview open over tab 1, previewing terminal 1: one terminal, two
    // views. Tab 2 has had no frame on the GPU, so the window can hold
    // nothing else: what it holds beyond the pane is the preview's.
    app.open_overview(OverviewRequest::Show);
    let view = witty_view(&app);
    app.overview_view(view);
    select_term(&mut app, term(1));
    // egui lays the sheet out in the first frame.
    for _ in 0..2 {
        app.gpu_frame(&gpu);
    }
    let with_preview = gpu.held_bytes();
    assert!(
        with_preview > pane,
        "terminal 1's pane and its preview: {with_preview} bytes"
    );
    let preview = with_preview - pane;
    let size_of_1 = preview_size(&mut app);

    // Tab 2 shown under the Overview, which still previews terminal 1: the
    // pane of terminal 1, hidden, gives its buffer back; its preview keeps
    // its own.
    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);
    assert_eq!(app.previewed(), Some(term(1)));
    assert_eq!(
        gpu.held_bytes(),
        pane + preview,
        "tab 2's pane and the preview of terminal 1; terminal 1's pane, hidden, gave its buffer back"
    );

    // Back to tab 1, previewing terminal 2, whose tab is now hidden.
    show_tab(&mut app, 0);
    select_term(&mut app, term(2));
    app.gpu_frame(&gpu);
    assert_eq!(
        preview_size(&mut app),
        size_of_1,
        "the two previews are the same size"
    );
    assert_eq!(
        gpu.held_bytes(),
        pane + preview,
        "tab 1's pane and the preview of terminal 2; terminal 2's pane, hidden, gave its buffer back"
    );

    // Nothing to preview: the preview gives its buffer back, and the shown
    // pane keeps its own.
    app.overview.as_mut().expect("open").set_query("zzz");
    app.gpu_frame(&gpu);
    assert_eq!(app.previewed(), None);
    assert_eq!(gpu.held_bytes(), pane, "terminal 1's pane alone");
}

#[test]
#[ignore = "needs a GPU"]
fn a_hidden_scratch_terminal_holds_no_instance_bytes() {
    let gpu = TestGpu::new();
    let mut app = ClientApp::for_test();
    let mut hidden = with_scratch(tabs(&[(1, 1)], 0), term(3));
    hidden.scratch.as_mut().expect("a scratch terminal").shown = false;
    let mut shown = hidden.clone();
    shown.scratch.as_mut().expect("a scratch terminal").shown = true;
    app.show(hidden.clone());
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(3), term_view(80, 24, 0, 0));
    same_size(&app, &[term(1), term(3)]);
    app.gpu_frame(&gpu);
    let one = gpu.held_bytes();
    assert!(one > 0, "the tab's pane holds a buffer");

    app.show(shown);
    app.gpu_frame(&gpu);
    assert_eq!(
        gpu.held_bytes(),
        2 * one,
        "the tab's pane and the scratch terminal's"
    );

    app.show(hidden);
    app.gpu_frame(&gpu);
    assert!(
        app.mirror.term(term(3)).is_some(),
        "the window keeps the hidden scratch terminal's screen"
    );
    assert_eq!(
        gpu.held_bytes(),
        one,
        "the tab's pane alone: the scratch terminal, hidden, gave its buffer back"
    );
}

#[test]
#[ignore = "needs a GPU"]
fn a_tab_moved_to_another_window_leaves_no_view_here() {
    let gpu = TestGpu::new();
    let mut app = two_tabs();
    same_size(&app, &[term(1), term(2)]);
    show_tab(&mut app, 1);
    app.gpu_frame(&gpu);
    let one = gpu.held_bytes();
    assert!(one > 0, "tab 2's pane holds a buffer");

    // Tab 2 went to another window: this window's view no longer has it,
    // and shows tab 1.
    app.show(tabs(&[(1, 1)], 0));
    app.gpu_frame(&gpu);
    assert!(app.mirror.term(term(2)).is_none());
    assert_eq!(gpu.held_bytes(), one, "tab 1's pane alone");
}
