//! List glyphs share a 16 point box so text never depends on font coverage.
use crate::hover::Hover as _;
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
    Pin,
    Star,
    Filter,
    Inspect,
    Commit,
    Changes,
    Tree,
}

impl Icon {
    pub(super) fn menu_button(self, ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
        let r = ui.add_sized(vec2(26., 24.), egui::Button::selectable(selected, ""));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
        self.paint(ui, r.rect.center(), ui.style().interact(&r).fg_stroke.color);
        if r.clicked() {
            ui.close();
        }
        r.hover_text(label)
    }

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
            Self::Star => line(STAR_OUTLINE),
            Self::Pin => {
                line(PIN_OUTLINE);
                line(&[(-3.5, 3.5), (-7., 7.)]);
            }
            Self::Filter => line(&[
                (-6., -6.),
                (6., -6.),
                (1.5, 0.),
                (1.5, 5.),
                (-1.5, 7.),
                (-1.5, 0.),
                (-6., -6.),
            ]),
            Self::Commit => commit(ui, mid, s),
            Self::Changes => {
                frame(11., 14.);
                line(&[(-2., -2.), (2., -2.)]);
                line(&[(0., -4.), (0., 0.)]);
                line(&[(-2., 3.), (2., 3.)]);
            }
            Self::Tree => tree(ui, mid, s),
            Self::Inspect => {
                line(INSPECT_OUTLINE);
                p.circle_filled(mid, 2.3, ink);
            }
            Self::Branch => {
                for (x, y) in [(-5., -5.), (-5., 5.), (5., -4.)] {
                    p.circle_stroke(mid + vec2(x, y), 1.9, s);
                }
                line(&[(-5., -3.), (-5., 3.)]);
                line(&[(5., -2.), (5., 0.), (-5., 3.)]);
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

const STAR_OUTLINE: &[(f32, f32)] = &[
    (0., -7.),
    (2., -2.),
    (7., -2.),
    (3., 1.5),
    (4.5, 6.),
    (0., 3.5),
    (-4.5, 6.),
    (-3., 1.5),
    (-7., -2.),
    (-2., -2.),
    (0., -7.),
];

const PIN_OUTLINE: &[(f32, f32)] = &[
    (-6., 1.),
    (-3., -2.),
    (0., -2.),
    (3., -5.),
    (2., -6.),
    (6., -2.),
    (5., -3.),
    (2., 0.),
    (2., 3.),
    (-1., 6.),
    (-6., 1.),
];

const INSPECT_OUTLINE: &[(f32, f32)] = &[
    (-7., 0.),
    (-4., -3.5),
    (0., -5.),
    (4., -3.5),
    (7., 0.),
    (4., 3.5),
    (0., 5.),
    (-4., 3.5),
    (-7., 0.),
];

fn tree(ui: &Ui, mid: Pos2, s: Stroke) {
    let p = ui.painter();
    p.line_segment([mid + vec2(-6., -6.), mid + vec2(-6., 5.)], s);
    for y in [-4., 5.] {
        p.line_segment([mid + vec2(-6., y), mid + vec2(-2., y)], s);
        p.rect_stroke(
            egui::Rect::from_center_size(mid + vec2(2.5, y), vec2(8., 5.)),
            1.,
            s,
            egui::StrokeKind::Middle,
        );
    }
}

fn commit(ui: &Ui, mid: Pos2, s: Stroke) {
    let p = ui.painter();
    for x in [-1., 1.] {
        p.line_segment([mid + vec2(7. * x, 0.), mid + vec2(3. * x, 0.)], s);
    }
    p.circle_stroke(mid, 3., s);
}
