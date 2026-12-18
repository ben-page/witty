use super::*;
use crate::grid::{CURSOR_SLOTS, PaneFocus, SLOTS_PER_CELL};
use crate::pipeline::INSTANCE_SIZE;
use witty_protocol::flags;

const VP: [f32; 2] = [80.0, 48.0];

/// The cell at row-major index `i`, marking its row (the only way to write one).
fn cell_mut(g: &mut GridView, i: usize) -> &mut witty_protocol::DecodedCell {
    let cols = usize::from(g.cols());
    &mut g.row_mut(u16::try_from(i / cols).unwrap())[i % cols]
}

fn palette() -> Palette {
    Palette::new(&witty_config::ColorScheme::default())
}

/// What one frame's plan said, copied out of the borrow.
#[derive(Debug, PartialEq)]
struct Seen {
    full: bool,
    clear: bool,
    rows: Vec<u16>,
    cursor: bool,
    slots: u64,
    new_buffer: Option<u64>,
}

/// Plans a frame at `epoch` and `viewport_px`, then records it as settled, as `prepare` does.
fn frame_at(fm: &mut FrameMemory, grid: &mut GridView, epoch: u64, viewport_px: [f32; 2]) -> Seen {
    let plan = fm
        .plan(grid, epoch, viewport_px, &palette())
        .expect("a drawable grid");
    let seen = Seen {
        full: plan.full,
        clear: plan.clear,
        rows: plan.rows.to_vec(),
        cursor: plan.cursor.is_some(),
        slots: plan.slots,
        new_buffer: plan.new_buffer,
    };
    fm.settle(Some(epoch));
    seen
}

fn frame(fm: &mut FrameMemory, grid: &mut GridView) -> Seen {
    frame_at(fm, grid, 0, VP)
}

/// Rows rebuilt by a frame that is not expected to rebuild in full.
fn partial(fm: &mut FrameMemory, grid: &mut GridView) -> Vec<u16> {
    let seen = frame(fm, grid);
    assert!(!seen.full, "expected a partial frame, got {seen:?}");
    seen.rows
}

/// A memory that has drawn `grid` once, settled.
fn drawn(grid: &mut GridView) -> FrameMemory {
    let mut fm = FrameMemory::new(device_slots());
    frame(&mut fm, grid);
    fm
}

fn sel(start: (u16, u16), end: (u16, u16)) -> SelRange {
    SelRange {
        start,
        end,
        block: false,
    }
}

fn slots_for(cols: u16, rows: u16) -> u64 {
    1 + u64::from(cols) * u64::from(rows) * SLOTS_PER_CELL as u64 + CURSOR_SLOTS as u64
}

/// The capacity a buffer for `slots` is made with: the slots plus an eighth.
fn sized(slots: u64) -> u64 {
    slots + slots / 8
}

/// Instance slots one buffer holds on a device with wgpu's default limits (256 MiB), the limits
/// egui-wgpu and the GPU tests request.
fn device_slots() -> u64 {
    egui_wgpu::wgpu::Limits::default().max_buffer_size / INSTANCE_SIZE
}

mod buffers;
mod cursor;
mod overlays;
mod rebuild;
