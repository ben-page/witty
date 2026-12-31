//! The red bar beside each failed command (`[panes] mark_failed_commands`), in the pane's padding left of its grid:
//! it covers no text and moves none.

use egui::{CornerRadius, Rect, Ui, pos2};
use witty_render::PaneFocus;

use super::ClientApp;
use crate::panes::PANE_PAD;

/// The bar's width in points. The rest of [`PANE_PAD`] keeps it off the text.
const BAR_W: f32 = 3.0;

impl ClientApp {
    /// Draws the bars of the tab's panes, or of the scratch terminal. The tab's go under the split lines and the
    /// scratch terminal, the scratch terminal's over its fill.
    pub(super) fn draw_failed_marks(&self, ui: &Ui, scratch: bool) {
        let settings = self.settings.get();
        if !settings.panes.mark_failed_commands {
            return;
        }
        let row_h = self.cell_px.1 / self.ppp;
        let panes = if scratch {
            self.mirror
                .scratch_pane()
                .map_or(&[][..], std::slice::from_ref)
        } else {
            self.mirror.tab_panes()
        };
        for pane in panes {
            let Some(view) = self.mirror.term(pane.term) else {
                continue;
            };
            let color = if view.grid.focus == PaneFocus::Unfocused {
                let shown = 1.0 - settings.panes.unfocused_dim;
                self.chrome.failed_mark.gamma_multiply(shown)
            } else {
                self.chrome.failed_mark
            };
            let left = pane.grid.left() - PANE_PAD;
            let top = self.drawn(pane).top();
            // Rows next to each other are one bar, so no seam shows between them.
            for rows in view.failed_rows.chunk_by(|a, b| a + 1 == *b) {
                let [first, ..] = *rows else { continue };
                let last = rows[rows.len() - 1];
                let bar = Rect::from_min_max(
                    pos2(left, top + f32::from(first) * row_h),
                    pos2(left + BAR_W, top + (f32::from(last) + 1.0) * row_h),
                );
                let bar = bar.intersect(Rect::everything_below(pane.grid.top()));
                let bar = bar.intersect(Rect::everything_above(pane.grid.bottom()));
                if bar.is_positive() {
                    ui.painter().rect_filled(
                        super::scrollbar::snap_rect(bar, self.ppp),
                        CornerRadius::ZERO,
                        color,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Color32, FullOutput, Rect, Shape, pos2, vec2};
    use witty_config::SettingValue;
    use witty_protocol::SplitDir;

    use crate::app::ClientApp;
    use crate::app::test_support::{FrameIn, shapes, split, tabs, term, term_view, with_scratch};

    /// The bars drawn in `color`.
    fn bars(out: &FullOutput, color: Color32) -> Vec<Rect> {
        shapes(out)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.fill == color => Some(r.rect),
                _ => None,
            })
            .collect()
    }

    fn one_pane(failed: &[u16]) -> ClientApp {
        let mut app = ClientApp::for_test();
        app.show(tabs(&[(1, 1)], 0));
        let mut v = term_view(80, 24, 0, 0);
        v.failed_rows = failed.to_vec();
        app.add_term(term(1), v);
        app.settle();
        app
    }

    #[test]
    fn a_bar_stands_beside_each_run_of_failed_rows_and_touches_no_text() {
        let mut app = one_pane(&[1, 4, 5]);
        let grid = app.drawn_grid(term(1));
        let out = app.frame(FrameIn::idle());
        let at = |row: f32, rows: f32| {
            Rect::from_min_size(
                pos2(grid.left() - 4.0, grid.top() + row * 16.0),
                vec2(3.0, rows * 16.0),
            )
        };
        assert_eq!(
            bars(&out, app.chrome.failed_mark),
            [at(1.0, 1.0), at(4.0, 2.0)]
        );
    }

    #[test]
    fn nothing_is_drawn_without_failed_rows_or_past_the_pane() {
        for failed in [&[][..], &[2000]] {
            let mut app = one_pane(failed);
            let out = app.frame(FrameIn::idle());
            assert_eq!(bars(&out, app.chrome.failed_mark), []);
        }
    }

    #[test]
    fn the_setting_hides_the_bars_at_once_and_brings_them_back() {
        let mut app = one_pane(&[1]);
        for on in [false, true] {
            let mut settings = app.settings.get().clone();
            settings.panes.mark_failed_commands = on;
            app.reload_file(settings);
            app.settle();
            let out = app.frame(FrameIn::idle());
            assert_eq!(bars(&out, app.chrome.failed_mark).len(), usize::from(on));
        }
        let entry = witty_config::entry("panes.mark_failed_commands").expect("in the dialog");
        assert_eq!(entry.read(app.settings.get()), SettingValue::Bool(true));
    }

    #[test]
    fn a_pane_without_the_keyboard_dims_its_bar_with_its_text() {
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Right, term(1), term(2)));
        for n in [1, 2] {
            let mut v = term_view(80, 24, 0, 0);
            v.failed_rows = vec![0];
            app.add_term(term(n), v);
        }
        app.mirror.focus(term(1));
        app.settle();
        let out = app.frame(FrameIn::idle());
        let color = app.chrome.failed_mark;
        let dimmed = color.gamma_multiply(1.0 - app.settings.get().panes.unfocused_dim);
        assert_eq!((bars(&out, color).len(), bars(&out, dimmed).len()), (1, 1));
    }

    #[test]
    fn the_scratch_terminal_covers_the_tabs_bars_and_draws_its_own() {
        let mut app = ClientApp::for_test();
        app.show(with_scratch(tabs(&[(1, 1)], 0), term(9)));
        for (n, row) in [(1, 0), (9, 1)] {
            let mut v = term_view(80, 24, 0, 0);
            v.failed_rows = vec![row];
            app.add_term(term(n), v);
        }
        app.settle();
        let fill = app.mirror.scratch_rect().expect("shown");
        let out = app.frame(FrameIn::idle());
        let bar = |s: &Shape| matches!(s, Shape::Rect(r) if (r.rect.width() - 3.0).abs() < 0.01 && fill.contains_rect(r.rect));
        let all = shapes(&out);
        let bars: Vec<usize> = (0..all.len()).filter(|&i| bar(all[i])).collect();
        let cover = all
            .iter()
            .position(|s| matches!(s, Shape::Rect(r) if (r.rect.min - fill.min).length() < 1.0 && (r.rect.max - fill.max).length() < 1.0))
            .expect("the fill");
        assert_eq!(bars.len(), 2, "{bars:?}");
        assert!(
            bars[0] < cover && cover < bars[1],
            "{bars:?} around {cover}"
        );
    }
}
