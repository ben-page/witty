//! Git list glyphs share a 16 point box so text never depends on font coverage.
use egui::{Color32, Pos2, Stroke, Ui, vec2};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Worktree,
    Branch,
    Tag,
    Remote,
    Stash,
    Module,
    Folder,
    File,
    Terminal,
    Check,
}

impl Icon {
    pub(super) fn paint(self, ui: &Ui, mid: Pos2, ink: Color32) {
        let p = ui.painter();
        let s = Stroke::new(1.3, ink);
        let line = |points: &[(f32, f32)]| {
            p.add(egui::Shape::line(
                points.iter().map(|&(x, y)| mid + vec2(x, y)).collect(),
                s,
            ));
        };
        let frame = |w, h| {
            p.rect_stroke(
                egui::Rect::from_center_size(mid, vec2(w, h)),
                2.,
                s,
                egui::StrokeKind::Middle,
            );
        };
        match self {
            Self::Check => line(&[(-5., 0.), (-1., 4.), (6., -4.)]),
            Self::Branch => {
                for (x, y) in [(-4., -5.), (-4., 5.), (4., -4.)] {
                    p.circle_stroke(mid + vec2(x, y), 1.9, s);
                }
                line(&[(-4., -3.), (-4., 3.)]);
                line(&[(4., -2.), (4., 0.), (-4., 3.)]);
            }
            Self::Remote => {
                p.circle_stroke(mid, 6.5, s);
                line(&[(-6., 0.), (6., 0.)]);
                line(&[(0., -6.), (-2.5, 0.), (0., 6.), (2.5, 0.), (0., -6.)]);
            }
            Self::Tag => {
                line(&[
                    (-6., -6.),
                    (0., -6.),
                    (7., 1.),
                    (1., 7.),
                    (-6., 0.),
                    (-6., -6.),
                ]);
                p.circle_filled(mid - vec2(3., 3.), 1.3, ink);
            }
            Self::Stash => {
                frame(13., 10.);
                line(&[(-6., -2.), (6., -2.)]);
                line(&[(-2., 1.), (2., 1.)]);
            }
            Self::Folder | Self::Worktree | Self::Module => {
                line(&[
                    (-7., -5.),
                    (-2., -5.),
                    (0., -3.),
                    (7., -3.),
                    (7., 5.),
                    (-7., 5.),
                    (-7., -5.),
                ]);
                match self {
                    Self::Worktree => line(&[(-4., 1.), (4., 1.)]),
                    Self::Module => line(&[(-3., 3.), (2., -1.), (2., 2.)]),
                    _ => {}
                }
            }
            Self::File => {
                frame(10., 13.);
                line(&[(-2., -2.), (2., -2.)]);
                line(&[(-2., 1.), (2., 1.)]);
            }
            Self::Terminal => {
                frame(14., 11.);
                line(&[(-4., -2.), (-2., 0.), (-4., 2.)]);
                line(&[(0., 2.), (4., 2.)]);
            }
        }
    }
}
