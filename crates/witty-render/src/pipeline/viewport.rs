//! The viewport a terminal's paint callback draws into.
//!
//! egui-wgpu (0.38, `Renderer::render`) sets the viewport to the callback rect before it calls
//! `paint`, but clamped to the screen (`epaint::ViewportInPixels::from_points`). A pane that
//! draws a terminal larger than itself anchors it bottom-left, so its callback rect can reach
//! above the window or past its right edge; clamped, the grid would be squeezed into what is
//! left. `paint` sets the whole rect again, unclamped; the scissor (the callback's clip rect,
//! the pane) still cuts what shows.

/// The viewport `(x, y, width, height)` in physical pixels for a callback of `rect` (points) at
/// `ppp`, each edge rounded as egui-wgpu rounds it but not clamped to the screen: where the rect
/// is on screen, the viewport egui-wgpu set. `None` when it is empty or wgpu would refuse it: a
/// side longer than `max_dim` (the device's `max_texture_dimension_2d`), or an edge further than
/// twice that from the target's origin.
pub(super) fn callback_viewport(rect: egui::Rect, ppp: f32, max_dim: u32) -> Option<[f32; 4]> {
    let edge = |v: f32| (v * ppp).round();
    let (left, top) = (edge(rect.min.x), edge(rect.min.y));
    let (w, h) = (edge(rect.max.x) - left, edge(rect.max.y) - top);
    // wgpu's own bounds (`set_viewport` in wgpu-core's render pass), as f32 as it checks them.
    #[expect(
        clippy::cast_precision_loss,
        reason = "texture dimensions are far below 2^24"
    )]
    let max = max_dim as f32;
    let range = 2.0 * max;
    let valid = w > 0.0
        && h > 0.0
        && w <= max
        && h <= max
        && left >= -range
        && top >= -range
        && left + w <= range - 1.0
        && top + h <= range - 1.0;
    valid.then_some([left, top, w, h])
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2};

    const MAX: u32 = 8192;

    #[test]
    fn a_rect_on_screen_keeps_egui_wgpus_viewport() {
        let r = Rect::from_min_max(pos2(10.2, 20.0), pos2(410.0, 320.6));
        assert_eq!(
            callback_viewport(r, 1.5, MAX),
            Some([15.0, 30.0, 600.0, 451.0])
        );
    }

    #[test]
    fn a_rect_above_the_screen_keeps_its_size() {
        // 960 x 480 pt reaching 90 pt above the window's top.
        let r = Rect::from_min_max(pos2(0.0, -90.0), pos2(960.0, 390.0));
        assert_eq!(
            callback_viewport(r, 2.0, MAX),
            Some([0.0, -180.0, 1920.0, 960.0])
        );
    }

    #[test]
    fn a_viewport_wgpu_would_refuse_is_left_to_egui() {
        let wide = Rect::from_min_max(pos2(0.0, 0.0), pos2(8193.0, 10.0));
        assert_eq!(callback_viewport(wide, 1.0, MAX), None);
        let far = Rect::from_min_max(pos2(0.0, -16385.0), pos2(10.0, -16000.0));
        assert_eq!(callback_viewport(far, 1.0, MAX), None);
        let empty = Rect::from_min_max(pos2(5.0, 5.0), pos2(5.0, 50.0));
        assert_eq!(callback_viewport(empty, 1.0, MAX), None);
    }
}
