//! `RenderResources::prepare` benches on a headless GPU device: every row dirty, and one row
//! dirty, at 200x50 with a fixed viewport; a viewport change alone (a sub-cell drag of the paint
//! rect, no row dirty) at 200x50; the first prepare of a new renderer (a tab shown again) at
//! 200x50 and 426x113, on a warm atlas; and a prepare after the atlas is cleared, so every glyph is
//! rasterized (`atlas_miss_200x50`: read it against `full_200x50`, the difference is the miss
//! cost). Fails, naming what is missing, when the machine has no
//! adapter (`tests/support/gpu.rs`). Setup, dropping the cold renderer and the per-iteration queue
//! flush stay untimed.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

#[path = "../tests/support/gpu.rs"]
mod gpu;

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::measurement::WallTime;
use criterion::{BenchmarkGroup, Criterion, criterion_group, criterion_main};
use egui_wgpu::wgpu;
use jetty_config::{ColorScheme, FontSettings};
use jetty_protocol::{Color, DecodedCell, Style, TerminalId, flags};
use jetty_render::{GridView, RenderResources, RenderShared, ViewKey};

const COLS: u16 = 200;
const ROWS: u16 = 50;

/// The size of a maximised terminal on a large screen (#224).
const BIG_COLS: u16 = 426;
const BIG_ROWS: u16 = 113;

fn mixed_grid(cols: u16, rows: u16) -> GridView {
    let mut grid = GridView::new(cols, rows);
    for r in 0..rows {
        for (c, cell) in grid.row_mut(r).iter_mut().enumerate() {
            let i = usize::from(r) * usize::from(cols) + c;
            let mut style = Style::default();
            match (i / 8) % 4 {
                0 => {}
                1 => style.fg = Color::Indexed(u8::try_from(i % 256).unwrap()),
                2 => {
                    style.fg = Color::Rgb(200, 120, 20);
                    style.bg = Color::Indexed(4);
                    style.flags = flags::BOLD;
                }
                _ => {
                    style.bg = Color::Rgb(10, 10, 60);
                    style.flags = flags::UNDERLINE;
                }
            }
            *cell = DecodedCell {
                text: char::from(b'a' + u8::try_from(i % 26).unwrap()).to_string(),
                style,
                wide_spacer: false,
            };
        }
    }
    grid
}

/// A glyph-atlas miss: the atlas is cleared (same font, so a pure miss), then every row is built
/// and every glyph rasterized again.
fn atlas_miss(
    group: &mut BenchmarkGroup<'_, WallTime>,
    res: &mut RenderResources,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    grid: &mut GridView,
    vp: [f32; 2],
) {
    let term = ViewKey::Terminal(TerminalId::from(1));
    group.bench_function("atlas_miss_200x50", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for _ in 0..iters {
                // Untimed: clear the atlas.
                res.shared.set_font(&FontSettings::default(), 1.0);
                grid.mark_clean();
                let start = Instant::now();
                let stats = res.prepare(term, device, queue, grid, black_box(vp));
                total += start.elapsed();
                // Untimed: the miss happened and every row was rebuilt.
                assert!(stats.glyphs_rasterized > 0, "the atlas was not cleared");
                assert_eq!(stats.rows_rebuilt, u32::from(ROWS));
                black_box(stats);
                queue.submit([]);
                let _ = device.poll(wgpu::PollType::Poll);
            }
            total
        });
    });
}

fn prepare(c: &mut Criterion) {
    let (device, queue) = gpu::headless_device();
    let shared = RenderShared::new(
        &device,
        wgpu::TextureFormat::Rgba8Unorm,
        &FontSettings::default(),
        "Noto Color Emoji",
        &ColorScheme::default(),
        1.0,
        // The bench measures drawing, not which font the system names.
        Vec::new,
    );
    let (cw, ch) = shared.cell_size();
    let vp = [cw * f32::from(COLS), ch * f32::from(ROWS)];
    let mut res = RenderResources::new(shared);
    let term = ViewKey::Terminal(TerminalId::from(1));
    let mut grid = mixed_grid(COLS, ROWS);
    // Warm the atlas and buffers before timing.
    res.prepare(term, &device, &queue, &mut grid, vp);

    let mut group = c.benchmark_group("prepare");
    for (name, all_rows) in [("full_200x50", true), ("one_row_200x50", false)] {
        group.bench_function(name, |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    grid.mark_clean();
                    if all_rows {
                        for r in 0..ROWS {
                            grid.row_mut(r);
                        }
                    } else {
                        grid.row_mut(ROWS / 2);
                    }
                    let start = Instant::now();
                    let stats = res.prepare(term, &device, &queue, &mut grid, black_box(vp));
                    total += start.elapsed();
                    black_box(stats);
                    // Untimed: flush queued uploads so they do not pile up across iterations.
                    queue.submit([]);
                    let _ = device.poll(wgpu::PollType::Poll);
                }
                total
            });
        });
    }
    group.finish();

    // The viewport-only and cold-renderer ids, timed as the atlas benches are.
    let mut group = c.benchmark_group("prepare");
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(3));
    // A sub-cell drag of the window edge: the paint rect changes size, no row is dirty.
    let wider = [vp[0] + 1.0, vp[1]];
    group.bench_function("viewport_only_200x50", |b| {
        b.iter_custom(|iters| {
            let mut total = Duration::ZERO;
            for i in 0..iters {
                grid.mark_clean();
                let at = if i % 2 == 0 { wider } else { vp };
                let start = Instant::now();
                let stats = res.prepare(term, &device, &queue, &mut grid, black_box(at));
                total += start.elapsed();
                black_box(stats);
                queue.submit([]);
                let _ = device.poll(wgpu::PollType::Poll);
            }
            total
        });
    });
    // A renderer's first prepare: its buffers are made and every row is built, on the warm atlas.
    let cold = ViewKey::Terminal(TerminalId::from(2));
    let mut big = mixed_grid(BIG_COLS, BIG_ROWS);
    let big_vp = [cw * f32::from(BIG_COLS), ch * f32::from(BIG_ROWS)];
    res.prepare(cold, &device, &queue, &mut big, big_vp);
    res.remove(cold);
    for (name, g, at) in [
        ("cold_renderer_200x50", &mut grid, vp),
        ("cold_renderer_426x113", &mut big, big_vp),
    ] {
        group.bench_function(name, |b| {
            b.iter_custom(|iters| {
                let mut total = Duration::ZERO;
                for _ in 0..iters {
                    // Untimed: drop the renderer the last iteration made.
                    res.remove(cold);
                    queue.submit([]);
                    let _ = device.poll(wgpu::PollType::Poll);
                    let start = Instant::now();
                    let stats = res.prepare(cold, &device, &queue, g, black_box(at));
                    total += start.elapsed();
                    black_box(stats);
                    queue.submit([]);
                    let _ = device.poll(wgpu::PollType::Poll);
                }
                total
            });
        });
    }
    atlas_miss(&mut group, &mut res, &device, &queue, &mut grid, vp);
    group.finish();
}

criterion_group!(benches, prepare);
criterion_main!(benches);
