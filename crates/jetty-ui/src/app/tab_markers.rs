//! The Tab markers legend: what the marks on a tab mean. Each status marker
//! and the repo marker are drawn by the painters the tabs use
//! ([`crate::tabs::draw_marker`], [`crate::tabs::paint_repo_marker`]), so the
//! legend cannot drift from the tab bar.

use egui::{Color32, Context, CornerRadius, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use jetty_config::RepoMarker;
use jetty_protocol::StatusView;

use super::dialog_frame::{NARROW, dialog};
use super::help::close_row;
use crate::chrome::{ChromeColors, color32};
use crate::status::marker;
use crate::tabs::{TAB_H, draw_marker, paint_repo_marker};

/// The palette slot the repo example's tint comes from.
pub(super) const SAMPLE_TINT: usize = 4;

/// The statuses the legend lists, loudest first: those with a marker.
const LISTED: [StatusView; 6] = [
    StatusView::NeedsYou,
    StatusView::Failed,
    StatusView::Done,
    StatusView::GoneQuiet,
    StatusView::Working,
    StatusView::NewOutput,
];

/// The width of the sample tab the repo marker is drawn on, in points.
const SAMPLE_W: f32 = 96.0;
/// The side of a status marker's slot, in points.
const SLOT: f32 = 14.0;

/// Shows the legend for one frame in `app`'s scheme and repo marker setting.
pub(super) fn show_for(app: &super::ClientApp) -> bool {
    let tint = color32(app.settings.get().colors.palette[SAMPLE_TINT]);
    show(&app.ctx, &app.chrome, app.settings.tab_repo_marker(), tint)
}

/// Shows the legend for one frame, the repo example in `repo` style and
/// `tint`. Returns whether it should close (Close, or Escape).
pub(super) fn show(ctx: &Context, colors: &ChromeColors, repo: RepoMarker, tint: Color32) -> bool {
    let body = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        for status in LISTED {
            let Some(m) = marker(status) else { continue };
            ui.horizontal(|ui| {
                let (slot, _) = ui.allocate_exact_size(vec2(SLOT, SLOT), Sense::hover());
                draw_marker(ui.painter(), slot, &m);
                ui.label(RichText::new(m.label).color(colors.strong));
            });
        }
        ui.horizontal(|ui| {
            let (sample, _) = ui.allocate_exact_size(vec2(SAMPLE_W, TAB_H), Sense::hover());
            let painter = ui.painter();
            painter.rect(
                sample,
                CornerRadius::same(crate::tabs::RADIUS),
                colors.tab,
                Stroke::new(1.0, colors.tab_edge),
                StrokeKind::Inside,
            );
            paint_repo_marker(painter, sample, tint, repo);
            ui.label(RichText::new("Same colour, same git repo").color(colors.text));
        });
    };
    dialog(ctx, NARROW, body, close_row)
}

#[cfg(test)]
mod tests {
    use egui::{FullOutput, Shape};

    use super::*;
    use crate::app::test_support::AREA;
    use crate::app::{ClientApp, Dialog};

    fn shapes(out: &FullOutput) -> Vec<&Shape> {
        fn walk<'a>(s: &'a Shape, all: &mut Vec<&'a Shape>) {
            if let Shape::Vec(v) = s {
                for s in v {
                    walk(s, all);
                }
            } else {
                all.push(s);
            }
        }
        let mut all = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut all));
        all
    }

    fn legend(app: &mut ClientApp) -> FullOutput {
        app.close_dialog();
        app.run(crate::command::Command::ShowTabMarkers);
        assert!(matches!(app.dialog.as_ref(), Some(Dialog::TabMarkers)));
        app.show_dialog(AREA, 8, Vec::new())
    }

    fn texts(out: &FullOutput) -> Vec<String> {
        shapes(out)
            .iter()
            .filter_map(|s| match s {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// Every status, by an exhaustive match: a new one fails to compile here
    /// until the legend decides whether it lists it.
    fn lists(status: StatusView) -> bool {
        match status {
            StatusView::NeedsYou
            | StatusView::Failed
            | StatusView::Done
            | StatusView::GoneQuiet
            | StatusView::Working
            | StatusView::NewOutput => true,
            StatusView::Idle => false,
        }
    }

    #[test]
    fn the_legend_lists_every_marker() {
        let all = [
            StatusView::Idle,
            StatusView::NewOutput,
            StatusView::Working,
            StatusView::GoneQuiet,
            StatusView::Done,
            StatusView::Failed,
            StatusView::NeedsYou,
        ];
        let mut app = ClientApp::for_test();
        let text = texts(&legend(&mut app));
        let mut counted = 0;
        for status in all {
            assert_eq!(lists(status), marker(status).is_some(), "{status:?}");
            assert_eq!(lists(status), LISTED.contains(&status), "{status:?}");
            if let Some(m) = marker(status) {
                let n = text.iter().filter(|t| t.as_str() == m.label).count();
                assert_eq!(n, 1, "{} appears once in {text:?}", m.label);
                counted += 1;
            }
        }
        assert_eq!(counted, LISTED.len());
    }

    #[test]
    fn the_legend_shows_the_chosen_repo_marker() {
        let mut app = ClientApp::for_test();
        let tint = color32(app.settings.get().colors.palette[SAMPLE_TINT]);
        for style in [RepoMarker::Dot, RepoMarker::Underline] {
            app.settings.get_mut().tabs.repo_marker = style;
            let out = legend(&mut app);
            let found = shapes(&out).iter().any(|s| match (style, s) {
                (RepoMarker::Dot, Shape::Circle(c)) => c.fill == tint,
                (_, Shape::Rect(r)) => r.fill == tint && r.rect.height() < 4.0,
                _ => false,
            });
            assert!(found, "{style:?} is drawn in the sample tint");
            let dot = shapes(&out)
                .iter()
                .any(|s| matches!(s, Shape::Circle(c) if c.fill == tint));
            assert_eq!(dot, style == RepoMarker::Dot, "{style:?}");
            assert!(
                texts(&out)
                    .iter()
                    .any(|t| t == "Same colour, same git repo"),
                "the repo line"
            );
        }
    }
}
