//! A headless GPU for the window's tests ([`TestGpu`]): egui-wgpu's
//! [`RenderState`] on the default adapter, holding the window's
//! [`RenderResources`] drawn in the font bundled for tests
//! (`crates/jetty-render/testdata/fonts/`, ADR-0024), so no system font is
//! read. [`ClientApp::frame`] runs with no render state, so the panes'
//! renderer steps are skipped; [`ClientApp::gpu_frame`] is the same shown
//! frame with this render state, so they run.
//!
//! A test that uses it is `#[ignore = "needs a GPU"]` and runs with
//! `scripts/check-ignored.sh gpu`. Without an adapter [`TestGpu::new`]
//! panics, naming what is missing; it never skips.

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use egui::{FullOutput, RawInput, Rect};
use egui_wgpu::{RenderState, RendererOptions, WgpuConfiguration, wgpu};
use jetty_config::{ColorScheme, FontSettings, Settings};
use jetty_render::{
    RenderResources, RenderShared, ValidationPolicy, ViewKey, uncaptured_error_handler,
};

use super::ClientApp;
use super::test_support::{AREA, frame_instant};

/// The family of the font bundled for tests.
const TEST_FAMILY: &str = "Liberation Mono";

/// The font bundled for tests, as its file's bytes.
const TEST_FONT: &[u8] =
    include_bytes!("../../../jetty-render/testdata/fonts/LiberationMono-Regular.ttf");

/// The bytes of one view's instance buffer for a `cols` × `rows` grid, as
/// `jetty-render` sizes it (#224): a slot for the clear, seven per cell and
/// four for the cursor, plus an eighth, of 40 bytes each.
pub(super) fn view_bytes(cols: u16, rows: u16) -> u64 {
    let slots = 1 + u64::from(cols) * u64::from(rows) * 7 + 4;
    (slots + slots / 8) * 40
}

/// Wakes the thread blocked in [`block_on`].
struct ThreadWaker(std::thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs `f` to completion on this thread.
fn block_on<F: Future>(f: F) -> F::Output {
    let mut f = Box::pin(f);
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park();
    }
}

/// A headless render state with the window's [`RenderResources`] in it.
pub(super) struct TestGpu {
    rs: RenderState,
}

impl TestGpu {
    /// The render state egui-wgpu builds for a window, with no surface, and
    /// the window's renderer resources for [`Settings::default`]'s colours,
    /// drawn in the test font. A validation error panics. Panics, naming
    /// what is missing, when the machine has no adapter or it gives no
    /// device.
    pub(super) fn new() -> Self {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let rs = block_on(RenderState::create(
            &WgpuConfiguration::default(),
            &instance,
            None,
            RendererOptions::default(),
        ))
        .unwrap_or_else(|e| panic!("needs a GPU: no wgpu adapter or device ({e})"));
        rs.device
            .on_uncaptured_error(Arc::new(uncaptured_error_handler(ValidationPolicy::Panic)));
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_font_data(TEST_FONT.to_vec());
        let settings = Settings::default();
        let mut font: FontSettings = settings.font.clone();
        font.family = Some(TEST_FAMILY.to_owned());
        let colors: &ColorScheme = &settings.colors;
        let shared = RenderShared::with_font_db(
            &rs.device,
            rs.target_format,
            db,
            &font,
            &settings.emoji_font,
            colors,
            1.0,
        );
        rs.renderer
            .write()
            .callback_resources
            .insert(RenderResources::new(shared));
        Self { rs }
    }

    /// [`RenderResources::held_bytes`]: the bytes of every view's instance
    /// buffer.
    pub(super) fn held_bytes(&self) -> u64 {
        self.with_resources(RenderResources::held_bytes)
    }

    /// The cell size the views are drawn at, in pixels (the test font's).
    pub(super) fn cell_size(&self) -> (f32, f32) {
        self.with_resources(|res| res.shared.cell_size())
    }

    fn with_resources<T>(&self, f: impl FnOnce(&RenderResources) -> T) -> T {
        let renderer = self.rs.renderer.read();
        let res = renderer
            .callback_resources
            .get::<RenderResources>()
            .expect("the window's renderer resources");
        f(res)
    }

    /// Paints `key`'s view as its last prepare left it into an offscreen
    /// texture of `grid` (the paint rect it was prepared for, at one pixel
    /// per point), and returns each pixel's RGBA, row by row, over black.
    /// A view with no renderer paints nothing.
    pub(super) fn paint(&self, key: ViewKey, grid: Rect) -> Vec<Vec<[u8; 4]>> {
        let device = &self.rs.device;
        assert_eq!(
            self.rs.target_format,
            wgpu::TextureFormat::Rgba8Unorm,
            "pixels are read as RGBA"
        );
        // Truncation is the rect's whole pixels, as the viewport is.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (w, h) = (grid.width() as u32, grid.height() as u32);
        let size = wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.rs.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let row_bytes = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row_bytes * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: None,
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.with_resources(|res| res.paint_for_test(key, &mut pass));
        }
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: None,
                },
            },
            size,
        );
        self.rs.queue.submit([enc.finish()]);
        buf.slice(..)
            .map_async(wgpu::MapMode::Read, |r| r.expect("the readback maps"));
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device finishes the paint");
        let data = buf.slice(..).get_mapped_range().expect("the mapped range");
        data.chunks(row_bytes as usize)
            .map(|row| {
                row[..(w * 4) as usize]
                    .chunks(4)
                    .map(|p| [p[0], p[1], p[2], p[3]])
                    .collect()
            })
            .collect()
    }
}

impl ClientApp {
    /// One shown frame of no events, a second after the last pass, in a
    /// focused window of [`AREA`]: [`ClientApp::frame`]'s shown frame
    /// (`logic_frame` then `ui_frame`), with `gpu`'s render state, so the
    /// panes are prepared on it and the frame's end retires what it did not
    /// prepare. Returns what egui produced.
    pub(super) fn gpu_frame(&mut self, gpu: &TestGpu) -> FullOutput {
        let time = self.ctx.input(|i| i.time) + 1.0;
        let input = RawInput {
            screen_rect: Some(AREA),
            time: Some(time),
            focused: true,
            ..RawInput::default()
        };
        let now = frame_instant(time);
        let mut frame = eframe::Frame::_new_kittest();
        frame.wgpu_render_state = Some(gpu.rs.clone());
        self.run_pass(input, |app, ui| {
            app.logic_frame(&ui.ctx().clone(), &mut frame, now);
            app.ui_frame(ui, &mut frame);
        })
    }
}
