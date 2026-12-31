//! The panel's rows are laid out only where its view shows them. Each test
//! runs one input through two contexts: one draws the window's `rows_ui`,
//! the other the whole list with every row a widget (the rows as they were,
//! [`every_row`]). Every frame of the two must draw the same shapes and
//! report the same outcome (the row clicked, a running row on screen): the
//! same rows in view, the same content height (so sticking to the bottom,
//! the scroll bar and the scroll position are the same), and the same
//! expanded outputs.

use std::fmt::Write as _;

use egui::{
    Context, Event, FullOutput, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput,
    TouchPhase,
};
use witty_protocol::{ActivityEntryView, ServerMsg, TerminalId, WireText, WireVec};

use super::super::{OutputCache, OutputInput, PanelOutcome};
use super::*;
use crate::app::test_support::{shapes, text, window};
use crate::galley_cache::AtlasState;

/// The rows' wall clock: running rows show their time from it.
const NOW: u64 = 1_000_000_000;

fn term() -> TerminalId {
    TerminalId::from(1)
}

/// The chrome's colours for the default scheme.
fn colors() -> crate::chrome::ChromeColors {
    crate::chrome::chrome_colors(&witty_config::Settings::default().colors)
}

/// The rows as they were laid out: every row a widget each frame.
fn every_row(ui: &mut Ui, panel: &ActivityPanel, f: &mut PanelFrame<'_>) {
    let body = TextStyle::Body.resolve(ui.style());
    let mono = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui
        .text_style_height(&TextStyle::Body)
        .max(ui.text_style_height(&TextStyle::Monospace))
        + 6.0;
    ScrollArea::vertical()
        .id_salt(("witty-activity-rows", f.term.0))
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in panel.rows() {
                let fonts = (&body, &mono);
                if row_ui(ui, row, row_h, fonts, f) {
                    f.out.toggle = Some(row.entry.id);
                }
                if row.expanded {
                    output_ui(ui, row, &mono, f);
                }
            }
        });
}

/// Entries `ids`, in turn passed, failed, interrupted and running (every
/// 25th), each a command named by its id.
fn entries(ids: std::ops::RangeInclusive<u64>) -> ServerMsg {
    let entries = ids
        .map(|id| {
            let mut e = ActivityEntryView::default();
            e.id = id;
            e.command = WireText::cut(format!("cargo test {id}"));
            e.started_unix_ms = Some(NOW - id * 1000);
            e.state = match id % 4 {
                _ if id % 25 == 7 => EntryStateView::Running,
                1 => EntryStateView::Failed { exit: Some(2) },
                2 => EntryStateView::Interrupted,
                _ => EntryStateView::Passed,
            };
            if e.state != EntryStateView::Running {
                e.duration_ms = Some(id * 7);
            }
            e
        })
        .collect();
    ServerMsg::Activity {
        term: term(),
        reset: false,
        entries: WireVec::cut(entries),
    }
}

/// One side: a context, its panel and its outputs' state.
struct Side {
    ctx: Context,
    panel: ActivityPanel,
    outputs: OutputCache,
}

/// The panel's rect in the window.
fn panel_rect() -> Rect {
    Rect::from_min_max(pos2(40.0, 30.0), pos2(400.0, 630.0))
}

/// The two sides, fed the same input.
struct Twins {
    sides: [Side; 2],
    time: f64,
}

impl Twins {
    /// `n` entries, drawn with the chrome's fonts and style at `ppp`.
    fn new(n: u64, ppp: f32) -> Self {
        let side = || {
            let mut panel = ActivityPanel::new(term());
            panel.apply(&entries(1..=n));
            let ctx = Context::default();
            crate::chrome::install_fonts(&ctx);
            crate::chrome::apply_style(
                &ctx,
                &crate::chrome::chrome_colors(&witty_config::Settings::default().colors),
            );
            ctx.set_pixels_per_point(ppp);
            Side {
                ctx,
                panel,
                outputs: OutputCache::default(),
            }
        };
        Self {
            sides: [side(), side()],
            time: 0.0,
        }
    }

    /// Applies `msg` to both panels.
    fn apply(&mut self, msg: &ServerMsg) {
        for s in &mut self.sides {
            s.panel.apply(msg);
        }
    }

    /// One frame of each, a tenth of a second after the last, with `events`;
    /// panics unless the two drew the same shapes and reported the same.
    /// A row clicked is toggled on both. Returns the window's output.
    fn frame(&mut self, events: &[Event]) -> FullOutput {
        self.time += 0.1;
        let mut outs = Vec::new();
        for (i, s) in self.sides.iter_mut().enumerate() {
            let raw = RawInput {
                screen_rect: Some(window(600.0, 700.0)),
                time: Some(self.time),
                events: events.to_vec(),
                focused: true,
                ..RawInput::default()
            };
            let mut report = (None, false);
            let Side {
                ctx,
                panel,
                outputs,
            } = s;
            let mut out = ctx.run_ui(raw, |ui| {
                let input = OutputInput::Open {
                    pressed_panes: false,
                    escape: false,
                };
                outputs.begin_frame(|| AtlasState::of(ui.ctx()), input);
                let mut f = PanelFrame {
                    term: term(),
                    colors: &colors(),
                    now: NOW,
                    covered: None,
                    outputs,
                    page: None,
                    messages: None,
                    out: PanelOutcome::default(),
                };
                let rect = panel_rect();
                ui.scope_builder(
                    UiBuilder::new()
                        .max_rect(rect)
                        .layout(Layout::top_down(Align::Min)),
                    |ui| {
                        ui.set_clip_rect(rect);
                        if i == 0 {
                            rows_ui(ui, panel, &mut f);
                        } else {
                            every_row(ui, panel, &mut f);
                        }
                    },
                );
                report = (f.out.toggle, f.out.running_visible);
                outputs.end_frame(|| AtlasState::of(ui.ctx()));
            });
            // No renderer takes the font atlas: its updates are dropped.
            out.textures_delta.clear();
            if let Some(id) = report.0 {
                panel.toggle(id);
            }
            outs.push((out, report));
        }
        let drawn = |out: &FullOutput| -> Vec<String> {
            shapes(out).iter().map(|s| format!("{s:?}")).collect()
        };
        let (reference, want) = outs.pop().expect("two sides");
        let (out, got) = outs.pop().expect("two sides");
        let (mine, wanted) = (drawn(&out), drawn(&reference));
        if mine != wanted {
            let first = mine.iter().zip(&wanted).position(|(a, b)| a != b);
            panic!(
                "at {:.1} s the shapes differ ({} drawn, {} wanted); first difference at {first:?}:\n{:?}\nwanted\n{:?}",
                self.time,
                mine.len(),
                wanted.len(),
                first.and_then(|i| mine.get(i)),
                first.and_then(|i| wanted.get(i)),
            );
        }
        assert_eq!(got, want, "at {:.1} s: (toggled, running shown)", self.time);
        out
    }

    /// Clicks at `pos`: the pointer moves there, presses, releases.
    fn click(&mut self, pos: Pos2) -> FullOutput {
        self.frame(&[Event::PointerMoved(pos)]);
        self.frame(&[crate::test_events::primary(pos, true)]);
        self.frame(&[crate::test_events::primary(pos, false)])
    }

    /// Wheels the view by `dy` points (positive: up the list) with the
    /// pointer over the panel, then runs frames until the scroll settles.
    fn wheel(&mut self, dy: f32) -> FullOutput {
        let at = panel_rect().center();
        self.frame(&[
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, dy),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        let mut last = self.frame(&[]);
        for _ in 0..200 {
            let out = self.frame(&[]);
            let same = shapes(&out).len() == shapes(&last).len()
                && shapes(&out)
                    .iter()
                    .zip(shapes(&last))
                    .all(|(a, b)| format!("{a:?}") == format!("{b:?}"));
            last = out;
            if same {
                return last;
            }
        }
        panic!("the scroll settles");
    }

    /// Answers entry `id`'s output request on both sides.
    fn answer(&mut self, id: u64, output: &str, truncated: bool) {
        self.apply(&ServerMsg::ActivityOutput {
            term: term(),
            entry: id,
            text: WireText::cut(output),
            truncated,
        });
    }
}

/// Whether the row of entry `id` is drawn in `out`.
fn drawn(out: &FullOutput, id: u64) -> bool {
    let want = format!("cargo test {id}");
    shapes(out)
        .iter()
        .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == want))
}

#[test]
fn the_rows_draw_and_scroll_as_the_whole_list_does() {
    for ppp in [1.0, 1.25, 1.5] {
        rows_scroll_at(ppp);
    }
}

fn rows_scroll_at(ppp: f32) {
    let mut t = Twins::new(500, ppp);
    let out = t.frame(&[]);
    let out = if drawn(&out, 500) { out } else { t.frame(&[]) };
    assert!(drawn(&out, 500), "stuck to the bottom");
    assert!(!drawn(&out, 1));
    for dy in [7.0, 40.0, 333.3, 1234.5, 100_000.0] {
        t.wheel(dy);
    }
    let out = t.frame(&[]);
    assert!(drawn(&out, 1), "the top is in view");
    for dy in [-500.0, -2000.0, -100_000.0] {
        t.wheel(dy);
    }
    // New rows while at the bottom: the view follows them.
    t.apply(&entries(501..=520));
    t.frame(&[]);
    let out = t.frame(&[]);
    assert!(drawn(&out, 520), "still stuck to the bottom");
}

#[test]
fn expanded_rows_in_and_out_of_view_keep_their_place() {
    let mut t = Twins::new(500, 1.25);
    t.frame(&[]);
    // Open four rows: a long output, an empty one, one cut short and one
    // still loading; then scroll them out of view both ways and back.
    let long = (0..400).fold(String::new(), |mut s, i| {
        writeln!(s, "line {i}").expect("a String takes it");
        s
    });
    let answers: [(&str, bool); 4] = [(&long, false), ("", false), ("partial", true), ("", false)];
    let mut opened = Vec::new();
    for (k, (output, truncated)) in answers.into_iter().enumerate() {
        let out = t.wheel(if k == 0 { 0.0 } else { 150.0 });
        let in_view: Vec<u64> = (1..=500)
            .filter(|&id| drawn(&out, id) && !opened.contains(&id))
            .collect();
        let id = in_view[in_view.len() / 2];
        let at = text(&out, &format!("cargo test {id}")).1.center();
        t.click(at);
        assert!(t.sides[0].panel.is_expanded(id), "{id} opened");
        if k < 3 {
            t.answer(id, output, truncated);
        }
        opened.push(id);
        t.frame(&[]);
    }
    for dy in [3000.0, 100_000.0, -1500.0, -100_000.0, 2200.0] {
        t.wheel(dy);
    }
    // Close one from its row, as a click does.
    let out = t.wheel(-100_000.0);
    let shown = opened
        .iter()
        .copied()
        .find(|&id| drawn(&out, id))
        .expect("an opened row in view at the bottom");
    let at = text(&out, &format!("cargo test {shown}")).1.center();
    t.click(at);
    assert!(!t.sides[0].panel.is_expanded(shown), "{shown} closed");
    t.frame(&[]);
}

#[test]
fn a_hovered_row_shows_its_tooltip_and_a_running_row_ticks_only_in_view() {
    let mut t = Twins::new(500, 1.25);
    t.frame(&[]);
    // At the bottom a running row (482) is in view.
    let out = t.frame(&[]);
    assert!(drawn(&out, 482), "a running row in view");
    t.wheel(3000.0);
    let at = panel_rect().center();
    t.frame(&[Event::PointerMoved(at)]);
    let mut out = t.frame(&[]);
    for _ in 0..10 {
        out = t.frame(&[]);
    }
    // The tooltip repeats the hovered row's command.
    let texts: Vec<String> = shapes(&out)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    assert!(
        texts
            .iter()
            .any(|a| a.starts_with("cargo test") && texts.iter().filter(|b| *b == a).count() == 2),
        "a tooltip: {texts:?}"
    );
    t.wheel(100_000.0);
}

#[test]
fn accessible_activity_rows_follow_the_panel_view() {
    let mut twins = Twins::new(500, 1.0);
    twins.sides[0].ctx.enable_accesskit();
    let labels = |out: FullOutput| {
        out.platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .filter(|(_, n)| n.role() == egui::accesskit::Role::Button)
            .filter_map(|(_, n)| n.label().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    twins.frame(&[]);
    let bottom = labels(twins.frame(&[]));
    assert!(bottom.iter().any(|s| s.contains("cargo test 500 ")));
    assert!(!bottom.iter().any(|s| s.contains("cargo test 1 ")));
    twins.wheel(100_000.0);
    let top = labels(twins.frame(&[]));
    assert!(top.iter().any(|s| s.contains("cargo test 1 ")));
    assert!(!top.iter().any(|s| s.contains("cargo test 500 ")));
}
