//! Size Wrap tabs once per change of content, measures or available room.
//! Keep the last row natural unless shrinking avoids a second row entirely.

use witty_config::TabStyle;

use super::{
    GAP, Labels, PAD, PINNED_W, TabBarCache, TabText, fixed_w, glyphs_width, tab_rows_into,
};
use crate::tabs::TabBarModel;

impl TabBarCache {
    pub(super) fn fit_wrap(
        &mut self,
        model: &TabBarModel<'_>,
        labels: Labels<'_, '_>,
        width: f32,
        lead: f32,
        visible_rows: usize,
        glyph: impl Fn(char) -> f32 + Copy,
    ) {
        let fixed = fixed_w(model.repo_marker) + GAP;
        let last = (width - PINNED_W).max(1.0);
        let deficit = self.widths.iter().sum::<f32>() - (last - lead);
        self.adjust.resize(self.widths.len(), 0.0);
        if deficit > 0.0 && !self.widths.is_empty() {
            // Leave the gap, markers, close target and at least an ellipsis.
            let min = fixed + glyph('…');
            for (i, (delta, &w)) in self.adjust.iter_mut().zip(&self.widths).enumerate() {
                let min = min + labels.text(i, &model.tabs[i]).icon_width();
                *delta = ((w - GAP) * 0.15).min((w - min).max(0.0));
            }
            let capacity = self.adjust.iter().sum::<f32>();
            if deficit <= capacity {
                let fraction = deficit / capacity;
                resize(&mut self.widths, last - lead, |i| {
                    -self.adjust[i] * fraction
                });
                self.recut(0..model.tabs.len(), model, labels, glyph);
            }
        }
        tab_rows_into(
            &self.widths,
            width,
            last,
            lead,
            TabStyle::Wrap,
            &mut self.order,
            &mut self.rows,
        );
        // When the rows scroll vertically, any row can pass the pinned
        // New control. Reserve its column so every close button is reachable.
        let width = if self.rows.len() > visible_rows {
            tab_rows_into(
                &self.widths,
                last,
                last,
                lead,
                TabStyle::Wrap,
                &mut self.order,
                &mut self.rows,
            );
            last
        } else {
            width
        };
        for row in 0..self.rows.len().saturating_sub(1) {
            let range = self.rows[row].clone();
            let room = if row == 0 { width - lead } else { width };
            let widths = &mut self.widths[range.clone()];
            let spare = room - widths.iter().sum::<f32>();
            if widths.is_empty() || spare <= 0.0 {
                continue;
            }
            // Reveal clipped text first. If it all fits, share what remains
            // equally, including tabs whose labels were already whole.
            for i in range.clone() {
                let text = labels.text(i, &model.tabs[i]);
                self.adjust[i] = text.extra(
                    &self.titles[i],
                    &self.branches[i],
                    widths[i - range.start] - fixed - text.icon_width(),
                    spare,
                    glyph,
                );
            }
            let need = &self.adjust[range.clone()];
            let total = need.iter().sum::<f32>();
            let fraction = if total > spare { spare / total } else { 1.0 };
            #[allow(clippy::cast_precision_loss)] // The wire caps the tab count.
            let padding = (spare - total).max(0.0) / widths.len() as f32;
            resize(widths, room, |i| need[i] * fraction + padding);
            self.recut(range, model, labels, glyph);
        }
    }

    fn recut(
        &mut self,
        range: std::ops::Range<usize>,
        model: &TabBarModel<'_>,
        labels: Labels<'_, '_>,
        glyph: impl Fn(char) -> f32 + Copy,
    ) {
        for i in range {
            let text = labels.text(i, &model.tabs[i]);
            let budget = self.widths[i] - GAP - fixed_w(model.repo_marker) - text.icon_width();
            text.cut(budget, glyph, &mut self.titles[i], &mut self.branches[i]);
        }
    }
}

/// Put the rounding remainder on the last tab so the row still fits.
fn resize(widths: &mut [f32], room: f32, change: impl Fn(usize) -> f32) {
    if let Some((last, rest)) = widths.split_last_mut() {
        let mut used = 0.0;
        for (i, width) in rest.iter_mut().enumerate() {
            *width += change(i);
            used += *width;
        }
        *last = room - used;
    }
}

impl TabText<'_> {
    /// Extra room the full text could use, bounded by the free space.
    fn extra(
        self,
        title: &str,
        branch: &str,
        budget: f32,
        spare: f32,
        glyph: impl Fn(char) -> f32 + Copy,
    ) -> f32 {
        let measure = |s| glyphs_width(s, glyph, budget + spare);
        let full = match self {
            Self::Title(name, label, _) => {
                if name == title && label.unwrap_or_default() == branch {
                    return 0.0;
                }
                measure(name) + label.map_or(0.0, |b| PAD / 2.0 + measure(b))
            }
            Self::Git(_) | Self::File(..) => {
                let mut whole = String::new();
                self.git_title(budget + spare, glyph, &mut whole);
                if whole == title {
                    return 0.0;
                }
                measure(&whole)
            }
        };
        (full - budget).clamp(0.0, spare)
    }
}
