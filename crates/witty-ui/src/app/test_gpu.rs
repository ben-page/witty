//! A headless GPU for the window's tests ([`TestGpu`]): egui-wgpu's
//! [`RenderState`] on the default adapter, holding the window's
//! [`RenderResources`] drawn in the font bundled for tests
//! (`crates/witty-render/testdata/fonts/`, ADR-0024), so no system font is
//! read. [`ClientApp::frame`] runs with no render state, so the panes'
//! renderer steps are skipped; [`ClientApp::gpu_frame`] is the same shown
//! frame with this render state, so they run.
//!
//! A test that uses it is `#[ignore = "needs a GPU"]` and lives in
//! `gpu_tests`: `scripts/check-ignored.sh gpu` runs that module's tests
//! (its filter is the module's name), and no GPU test elsewhere. Without an
//! adapter [`TestGpu::new`] panics, naming what is missing; it never skips.

use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use egui::{FullOutput, Rect};
use egui_wgpu::{RenderState, RendererOptions, WgpuConfiguration, wgpu};
use witty_config::{ColorScheme, FontSettings, Settings};
use witty_render::{
    RenderResources, RenderShared, ValidationPolicy, ViewKey, uncaptured_error_handler,
};

use super::ClientApp;
use super::test_support::FrameIn;

/// The family of the font bundled for tests.
const TEST_FAMILY: &str = "Liberation Mono";

/// The font bundled for tests, as its file's bytes.
const TEST_FONT: &[u8] =
    include_bytes!("../../../witty-render/testdata/fonts/LiberationMono-Regular.ttf");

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
        self.read_pixels(grid, |pass| {
            self.with_resources(|res| res.paint_for_test(key, pass));
        })
    }

    /// Replay the grid callbacks and interleaved image meshes in egui's actual
    /// paint order, including the texture deltas from the same pass.
    pub(super) fn terminal_pixels(
        &self,
        ctx: &egui::Context,
        mut out: FullOutput,
    ) -> Vec<Vec<[u8; 4]>> {
        let rs = &self.rs;
        let mut renderer = rs.renderer.write();
        for (id, deltas) in &out.textures_delta.set {
            for delta in deltas {
                renderer.update_texture(&rs.device, &rs.queue, *id, delta);
            }
        }
        out.textures_delta.clear();
        let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
        let area = super::test_support::AREA;
        let screen = egui_wgpu::ScreenDescriptor {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            size_in_pixels: [area.width() as u32, area.height() as u32],
            pixels_per_point: out.pixels_per_point,
        };
        let mut enc = rs
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let cmds = renderer.update_buffers(&rs.device, &rs.queue, &mut enc, &jobs, &screen);
        rs.queue.submit(cmds.into_iter().chain([enc.finish()]));
        self.read_pixels(area, |pass| renderer.render(pass, &jobs, &screen))
    }

    fn read_pixels(
        &self,
        grid: Rect,
        paint: impl FnOnce(&mut wgpu::RenderPass<'static>),
    ) -> Vec<Vec<[u8; 4]>> {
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
            paint(&mut pass);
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
    /// [`ClientApp::frame`] of [`FrameIn::idle`] (no events, a second after
    /// the last pass, a shown, focused window), with `gpu`'s render state, so
    /// the panes are prepared on it and the frame's end retires what it did
    /// not prepare. Returns what egui produced.
    pub(super) fn gpu_frame(&mut self, gpu: &TestGpu) -> FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        frame.wgpu_render_state = Some(gpu.rs.clone());
        self.frame_in(FrameIn::idle(), &mut frame, |_| {})
    }
}
