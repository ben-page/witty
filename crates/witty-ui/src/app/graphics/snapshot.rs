//! One picture taken from a terminal for the side preview or the clipboard. It
//! keeps its source, so it outlives the placement it was taken from. Decode it
//! on a worker: a full raster can take longer than a frame.
use std::sync::Arc;

use egui::ColorImage;
use witty_protocol::ImageSource;

use super::{Graphics, ImagePalette, ImageView, Key, compose, decode};

#[derive(Clone, Debug)]
pub(in crate::app) struct Snapshot {
    source: Arc<ImageSource>,
    node: u16,
    palette: Option<Box<ImagePalette>>,
}

impl Snapshot {
    /// Every pixel the program sent, at the frame and in the colors shown when it was taken.
    pub(in crate::app) fn decode(&self) -> Option<ColorImage> {
        let palette = self.palette.as_deref();
        if self.source.animation.is_some() {
            compose::compose(&self.source, self.node, palette)
        } else {
            decode::with_palette(&self.source, palette)
        }
    }

    /// Whether both would decode to the same picture.
    pub(in crate::app) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
            && self.node == other.node
            && self.palette == other.palette
    }
}

impl Graphics {
    /// Takes `source` as `view` shows it now.
    pub(in crate::app) fn snapshot(
        &self,
        view: &ImageView<'_>,
        source: &Arc<ImageSource>,
    ) -> Snapshot {
        let node = source
            .animation
            .as_ref()
            .and(view.view.images.as_deref())
            .and_then(|layer| {
                let key = Key::Moving(layer.identity().as_ptr() as usize, source.id);
                self.players.get(&key)?.sample.node
            })
            .unwrap_or(0);
        Snapshot {
            source: Arc::clone(source),
            node,
            palette: compose::uses_palette(source).then(|| Box::new(view.palette())),
        }
    }
}
