//! Terminal image geometry and source lifetimes. The window supplies ready textures.
use egui::{Color32, Painter, Pos2, Rect, TextureId, Vec2, pos2, vec2};
use std::{collections::HashMap, sync::Arc};
use witty_protocol::{ImagePlacement, ImageSnapshot, ImageSource};

/// One terminal's placements, in paint order. A source keeps its identity while
/// scrolling. Removing it invalidates outstanding work even if an id recurs later.
#[derive(Debug, Default)]
pub struct ImageLayer {
    sources: HashMap<u64, Arc<ImageSource>>,
    placements: Vec<ImagePlacement>,
}

impl ImageLayer {
    /// Apply a validated snapshot from the same terminal. Wire generations are immutable.
    pub fn replace(&mut self, snapshot: &ImageSnapshot) {
        self.sources = snapshot
            .sources
            .iter()
            .map(|s| {
                let source = self
                    .sources
                    .remove(&s.id)
                    .unwrap_or_else(|| Arc::new(s.clone()));
                (s.id, source)
            })
            .collect();
        self.placements.clear();
        self.placements.extend_from_slice(&snapshot.placements);
        self.placements.sort_by_key(|p| p.z);
    }

    /// Paint after the grid, in stable z order, inside the caller's clip.
    /// `origin` is the first source cell in points, even for a cropped preview.
    pub fn paint(
        &self,
        painter: &Painter,
        origin: Pos2,
        cell_px: (f32, f32),
        mut texture: impl FnMut(&Arc<ImageSource>) -> Option<TextureId>,
    ) {
        let cell = vec2(cell_px.0, cell_px.1);
        let ppp = painter.ctx().pixels_per_point();
        for place in &self.placements {
            let Some(source) = self.sources.get(&place.source) else {
                continue;
            };
            let (dest, uv) = rectangles(place, source, origin, cell, ppp);
            if dest.is_positive()
                && dest.intersects(painter.clip_rect())
                && let Some(id) = texture(source)
            {
                painter.image(id, dest, uv, Color32::WHITE);
            }
        }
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
