//! Where the window's frames paint the panes: a terminal sized elsewhere (a
//! preview typed into it) at its own size on the grid's bottom-left corner,
//! cut at the grid; any other on the pane's grid, one still awaiting its
//! pane's size included.

use egui::{FullOutput, Rect, Shape};

use super::super::pane_size_tests::{taken_rect, taken_while_away};
use super::super::test_gpu::TestGpu;
use super::super::test_support::term;

/// The rect and the clip rect of each paint callback in `out`.
fn callbacks(out: &FullOutput) -> Vec<(Rect, Rect)> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Callback(cb) => Some((cb.rect, c.clip_rect)),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "needs a GPU"]
fn a_smaller_terminal_paints_bottom_left() {
    let gpu = TestGpu::new();
    let mut app = taken_while_away(|_| {});
    let out = app.gpu_frame(&gpu);
    let (grid1, grid2) = (app.pane_rects(term(1)).0, app.pane_rects(term(2)).0);
    let painted = callbacks(&out);
    // Terminal 1 at `TAKEN`, cut at its pane's grid; terminal 2 as before.
    assert!(
        painted.contains(&(taken_rect(&app), grid1)),
        "{painted:?} paints terminal 1 at {:?} in {grid1:?}",
        taken_rect(&app)
    );
    assert!(painted.contains(&(grid2, grid2)), "{painted:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_larger_terminal_paints_its_bottom_rows_cut_at_the_pane() {
    let gpu = TestGpu::new();
    let mut app = taken_while_away(|_| {});
    let grid = app.pane_rects(term(1)).0;
    // Taller and wider than the pane by 10 cells: it reaches past the
    // window's top.
    let (cols, rows) = super::super::overview_tests::pane_size(&app, term(1));
    let larger = super::super::pane_size_tests::sized(1, 3, (cols + 10, rows + 10));
    app.deliver(witty_protocol::ServerMsg::TermUpdate(larger));
    let out = app.gpu_frame(&gpu);
    let drawn = app.drawn_grid(term(1));
    assert!(drawn.top() < 0.0, "{drawn:?} reaches past the window's top");
    assert_eq!(drawn.left_bottom(), grid.left_bottom());
    let painted = callbacks(&out);
    assert!(painted.contains(&(drawn, grid)), "{painted:?}");
}

#[test]
#[ignore = "needs a GPU"]
fn a_new_terminal_awaiting_its_panes_size_paints_on_the_grid() {
    let gpu = TestGpu::new();
    let mut app = super::super::ClientApp::for_test();
    app.show(super::super::test_support::split(
        witty_protocol::SplitDir::Right,
        term(1),
        term(2),
    ));
    app.gpu_frame(&gpu);
    // The server's first screens, at its first size, before the panes' sizes land.
    for t in [1, 2] {
        let first = super::super::pane_size_tests::sized(t, 1, (80, 24));
        app.deliver(witty_protocol::ServerMsg::TermUpdate(first));
    }
    let out = app.gpu_frame(&gpu);
    let painted = callbacks(&out);
    for t in [1, 2] {
        let grid = app.pane_rects(term(t)).0;
        assert!(painted.contains(&(grid, grid)), "{t}: {painted:?}");
    }
}

/// Use the actual egui texture uploads and interleaved grid callbacks. A full
/// block is a deterministic solid fill, independent of the glyph rasterizer.
#[test]
#[ignore = "needs a GPU"]
fn kitty_z_order_crosses_background_and_text_and_blends_overlaps() {
    use super::super::test_support::{tabs, term_view};
    use witty_protocol::Color;
    let gpu = TestGpu::new();
    let mut app = super::super::ClientApp::for_test();
    app.cell_px = gpu.cell_size();
    app.show(tabs(&[(1, 1)], 0));
    let mut view = term_view(80, 24, 0, 0);
    let cells = view.grid.row_mut(1);
    for col in [0, 2, 3, 4] {
        cells[col].style.bg = Color::Rgb(0, 255, 0);
    }
    for col in [3, 4] {
        cells[col].text = "█".into();
        cells[col].style.fg = Color::Rgb(0, 255, 255);
    }
    let layer = overlapping_placements();
    app.add_term(term(1), view);
    app.gpu_frame(&gpu);
    let grid = app.pane_rects(term(1)).0;
    // Headless frames intentionally discard texture deltas. Queue the prepared
    // grid in a fresh pass that retains them for egui-wgpu.
    let ctx = egui::Context::default();
    let texture = |pixel| {
        ctx.load_texture(
            "terminal image",
            egui::ColorImage::filled([1, 1], pixel),
            egui::TextureOptions::LINEAR,
        )
    };
    let red = texture(egui::Color32::RED);
    let blue = texture(egui::Color32::from_rgba_unmultiplied(0, 0, 255, 128));
    let input = egui::RawInput {
        screen_rect: Some(super::super::test_support::AREA),
        ..Default::default()
    };
    let output = ctx.run_ui(input, |ui| {
        witty_render::TermCallback {
            key: witty_render::ViewKey::Terminal(term(1)),
        }
        .enqueue(
            ui.painter(),
            grid,
            Some(&layer),
            grid.min,
            gpu.cell_size(),
            |s| Some(if s.id == 1 { blue.id() } else { red.id() }),
        );
    });
    let pixels = gpu.terminal_pixels(&ctx, output);
    let (cw, ch) = gpu.cell_size();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let at = |col: f32| {
        pixels[(grid.top() + 1.5 * ch) as usize][(grid.left() + (col + 0.5) * cw) as usize]
    };
    assert_eq!(
        at(0.),
        [0, 255, 0, 255],
        "explicit background covers deep negative"
    );
    assert_eq!(
        at(1.),
        [255, 0, 0, 255],
        "default background below all images"
    );
    assert_eq!(
        at(2.),
        [255, 0, 0, 255],
        "the threshold is above explicit backgrounds"
    );
    assert_eq!(at(3.), [0, 255, 255, 255], "negative z stays under text");
    assert_eq!(at(4.), [255, 0, 0, 255], "zero z covers text");
    let [r, g, b, a] = at(5.);
    assert!(
        r.abs_diff(127) <= 1 && b.abs_diff(128) <= 1 && g == 0 && a == 255,
        "red below half-blue: {:?}",
        at(5.)
    );
}

fn overlapping_placements() -> witty_render::ImageLayer {
    use witty_protocol::{ImageBytes, ImageFormat, ImagePlacement, ImageSnapshot, ImageSource};
    let source = |id, rgba: &[u8]| ImageSource {
        animation: None,
        id,
        format: ImageFormat::Rgba,
        width: 1,
        height: 1,
        compressed: false,
        data: ImageBytes::try_new(rgba.into()).unwrap(),
    };
    let place = |source, col, z| ImagePlacement {
        source,
        col,
        z,
        row: 1,
        cols: 1,
        rows: 1,
        ..Default::default()
    };
    let split = i32::MIN / 2;
    let mut layer = witty_render::ImageLayer::default();
    layer.replace(&ImageSnapshot {
        // Source generations can run backwards relative to Kitty IDs. The
        // snapshot has already resolved ties, so the blue overlay comes last.
        sources: [source(2, &[255, 0, 0, 255]), source(1, &[0, 0, 255, 128])].into(),
        placements: [
            place(2, 0, split - 1),
            place(2, 1, i32::MIN),
            place(2, 2, split),
            place(2, 3, -1),
            place(2, 4, 0),
            place(2, 5, 1),
            place(1, 5, 1),
        ]
        .into(),
    });
    layer
}
