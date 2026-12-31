//! Terminal image geometry and source lifetimes. The window supplies ready textures.
use crate::pipeline::{GridCallback, GridPass, TermCallback};
use egui::{Color32, Painter, Pos2, Rect, TextureId, Vec2, pos2, vec2};
use std::{collections::HashMap, sync::Arc};
use witty_protocol::{ImagePlacement, ImageSnapshot, ImageSource};

/// One terminal's placements, in paint order. A source keeps its identity while
/// scrolling. Removing it invalidates outstanding work even if an id recurs later.
#[derive(Debug, Default)]
pub struct ImageLayer {
    identity: Arc<()>,
    sources: HashMap<u64, Arc<ImageSource>>,
    placements: Vec<ImagePlacement>,
}

impl ImageLayer {
    /// Playback state is local to this layer. A generation number alone is only
    /// unique within one terminal.
    #[must_use]
    pub fn identity(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.identity)
    }

    /// Reuse a generation unless its animation was edited or its playback controls changed.
    pub fn replace(&mut self, snapshot: &ImageSnapshot) {
        self.sources = snapshot
            .sources
            .iter()
            .map(|s| {
                let source = self
                    .sources
                    .remove(&s.id)
                    .filter(|old| {
                        old.animation.as_ref().map(|a| a.revision)
                            == s.animation.as_ref().map(|a| a.revision)
                    })
                    .unwrap_or_else(|| Arc::new(s.clone()));
                (s.id, source)
            })
            .collect();
        self.placements.clear();
        self.placements.extend_from_slice(&snapshot.placements);
        // Stable for equal z. The terminal resolves those ties by Kitty image
        // ID, which is independent of its source generation.
        self.placements.sort_by_key(|p| p.z);
    }

    /// The topmost image drawn over the text at `pos`, for the `origin` and
    /// cell size it is painted with. An image behind text is a backdrop: the
    /// point belongs to the text over it.
    #[must_use]
    pub fn at(
        &self,
        pos: Pos2,
        origin: Pos2,
        cell_px: (f32, f32),
        ppp: f32,
    ) -> Option<&Arc<ImageSource>> {
        let cell = vec2(cell_px.0, cell_px.1);
        self.placements
            .iter()
            .rev()
            .take_while(|p| p.z >= 0)
            .find_map(|p| {
                let source = self.sources.get(&p.source)?;
                let (dest, _) = rectangles(p, source, origin, cell, ppp);
                (dest.is_positive() && dest.contains(pos)).then_some(source)
            })
    }
}

impl TermCallback {
    /// Enqueue this grid and its images in Kitty paint order. `grid` is the
    /// prepared viewport. `origin` is the first source cell in points, even
    /// for a cropped preview whose first visible cell is elsewhere.
    pub fn enqueue(
        self,
        painter: &Painter,
        grid: Rect,
        layer: Option<&ImageLayer>,
        origin: Pos2,
        cell_px: (f32, f32),
        mut texture: impl FnMut(&Arc<ImageSource>) -> Option<TextureId>,
    ) {
        let draw = |part| {
            painter.add(egui_wgpu::Callback::new_paint_callback(
                grid,
                GridCallback {
                    key: self.key,
                    part,
                },
            ));
        };
        let Some(layer) = layer else {
            draw(GridPass::Whole);
            return;
        };
        let clipped = painter.with_clip_rect(grid);
        let cell = vec2(cell_px.0, cell_px.1);
        let ppp = painter.ctx().pixels_per_point();
        let mut images = |placements: &[ImagePlacement]| {
            for place in placements {
                let Some(source) = layer.sources.get(&place.source) else {
                    continue;
                };
                let (dest, uv) = rectangles(place, source, origin, cell, ppp);
                if dest.is_positive()
                    && dest.intersects(clipped.clip_rect())
                    && let Some(id) = texture(source)
                {
                    clipped.image(id, dest, uv, Color32::WHITE);
                }
            }
        };
        let placements = &layer.placements;
        let text = placements.partition_point(|p| p.z < 0);
        if text == 0 {
            draw(GridPass::Whole);
        } else {
            // The clear supplies the default background. Only explicit
            // backgrounds (including selection tints) occupy cell slots.
            let backgrounds = placements.partition_point(|p| p.z < i32::MIN / 2);
            draw(GridPass::Clear);
            images(&placements[..backgrounds]);
            draw(GridPass::Backgrounds);
            images(&placements[backgrounds..text]);
            draw(GridPass::Foreground);
        }
        images(&placements[text..]);
    }
}

fn rectangles(
    p: &ImagePlacement,
    source: &ImageSource,
    origin: Pos2,
    cell: Vec2,
    ppp: f32,
) -> (Rect, Rect) {
    let top = origin + vec2(p.col as f32, p.row as f32) * cell / ppp;
    let bottom = top + vec2(f32::from(p.cols), f32::from(p.rows)) * cell / ppp;
    let inset = vec2(f32::from(p.offset[0]), f32::from(p.offset[1])) / ppp;
    let dest = if let Some([width, height]) = p.dest_px {
        let pixels = vec2(width as f32, height as f32);
        Rect::from_min_max(top + inset, bottom.min(top + inset + pixels / ppp))
    } else {
        Rect::from_min_max(top + inset, bottom)
    };
    let [x, y, w, h] = p.crop.unwrap_or([0, 0, source.width, source.height]);
    let size = vec2(source.width as f32, source.height as f32);
    let uv = Rect::from_min_size(
        pos2(x as f32 / size.x, y as f32 / size.y),
        vec2(w as f32, h as f32) / size,
    );
    (dest, uv)
}

#[cfg(test)]
mod tests;
