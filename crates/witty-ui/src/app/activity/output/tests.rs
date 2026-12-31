//! An expanded row's output drawn alone, in a context with the chrome's fonts
//! and style, driven by egui input events: what it lays out, what it shows,
//! how far it scrolls, and what a selection holds. The harness is here; `layout`
//! holds the layout and scroll tests, `selection` the selection tests,
//! `gaps` those of a triple-click, Escape and multibyte text, and
//! `edge_scroll` those of a drag held past the view's edge.

use std::fmt::Write as _;

use egui::text::CCursor;
use egui::{
    Align, Context, Event, FullOutput, Galley, Layout, Modifiers, MouseWheelSource, MouseWheelUnit,
    OutputCommand, PointerButton, Pos2, RawInput, Rect, Shape, TextStyle, TouchPhase, UiBuilder,
    pos2, vec2,
};
use witty_protocol::{ActivityEntryView, TerminalId};

use super::super::{PanelFrame, PanelOutcome};
use super::chunks::{CHUNK_BYTES, CUT_LOOK_BACK, LINE_CUT_BYTES, split};
use super::*;
use crate::activity::RowView;
use crate::app::test_support::{shapes, text, window};
use crate::galley_cache::AtlasState;
use crate::test_events::{button, primary};

/// The entry whose output is drawn.
const ENTRY: u64 = 3;

fn term() -> TerminalId {
    TerminalId::from(1)
}

/// The chrome's colours for the default scheme.
fn colors() -> crate::chrome::ChromeColors {
    crate::chrome::chrome_colors(&witty_config::Settings::default().colors)
}

/// Where the output is drawn: `width` wide at the panel's place.
fn area(width: f32) -> Rect {
    Rect::from_min_size(pos2(40.0, 30.0), vec2(width, 600.0))
}

/// `n` lines of build output, numbered, `pad` repeats of a warning each.
fn lines(n: usize, pad: usize) -> String {
    (0..n).fold(String::new(), |mut s, i| {
        writeln!(
            s,
            "line {i:05}: Compiling crate-{i} {}",
            "warning ".repeat(i % pad)
        )
        .expect("a String takes it");
        s
    })
}

/// One output drawn the way the panel draws it.
struct Out {
    ctx: Context,
    outputs: OutputCache,
    entry: ActivityEntryView,
    /// The answer's text; `None` while it is loading.
    text: Option<String>,
    truncated: bool,
    width: f32,
    time: f64,
    /// Whether something covers the panes (a dialog, the Overview): the
    /// pointer and Escape are not the output's.
    covered: bool,
}

impl Out {
    fn new(text: Option<&str>, width: f32, ppp: f32) -> Self {
        let mut entry = ActivityEntryView::default();
        entry.id = ENTRY;
        Self {
            ctx: styled(ppp),
            outputs: OutputCache::default(),
            entry,
            text: text.map(str::to_owned),
            truncated: false,
            width,
            time: 0.0,
            covered: false,
        }
    }

    /// One frame, a tenth of a second after the last, with `events`.
    fn frame(&mut self, events: &[Event]) -> FullOutput {
        self.frame_after(0.1, events)
    }

    /// One frame, `dt` seconds after the last, with `events`.
    fn frame_after(&mut self, dt: f64, events: &[Event]) -> FullOutput {
        self.time += dt;
        let raw = input(self.time, events);
        // Nothing is drawn over the panes here, so every press is on them.
        let pressed_panes = events
            .iter()
            .any(|e| matches!(e, Event::PointerButton { pressed: true, .. }));
        let Self {
            ctx,
            outputs,
            entry,
            text,
            truncated,
            width,
            covered,
            ..
        } = self;
        let mut out = ctx.run_ui(raw, |ui| {
            let input = if *covered {
                OutputInput::Covered
            } else {
                OutputInput::Open {
                    pressed_panes,
                    escape: ui.input(|i| i.key_pressed(egui::Key::Escape)),
                }
            };
            outputs.begin_frame(|| AtlasState::of(ui.ctx()), input);
            let rect = area(*width);
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(rect)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(rect);
                    let mono = TextStyle::Monospace.resolve(ui.style());
                    let row = RowView {
                        entry,
                        command: "",
                        duration: "",
                        expanded: true,
                        output: text.as_deref().map(|text| OutputView {
                            text,
                            truncated: *truncated,
                            fetch: 1,
                        }),
                    };
                    let mut f = PanelFrame {
                        term: term(),
                        colors: &colors(),
                        now: 0,
                        covered: None,
                        outputs,
                        page: None,
                        messages: None,
                        out: PanelOutcome::default(),
                    };
                    output_ui(ui, row, &mono, &mut f);
                },
            );
            outputs.end_frame(|| AtlasState::of(ui.ctx()));
        });
        out.textures_delta.clear();
        out
    }

    /// A point in the middle of the output's view.
    fn middle(&self) -> Pos2 {
        let r = area(self.width);
        pos2(r.center().x, r.top() + 4.0 + OUTPUT_MAX_H / 2.0)
    }

    /// Wheels the output by `dy` points (positive: towards its start), then
    /// runs frames until the scroll settles.
    fn wheel(&mut self, dy: f32) -> FullOutput {
        self.frame(&[
            Event::PointerMoved(self.middle()),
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

    /// The text of the output.
    fn text(&self) -> &str {
        self.text.as_deref().expect("an answer")
    }

    /// The text the output's selection holds, which the Copy command copies.
    fn selected(&self) -> Option<&str> {
        let bytes = self
            .outputs
            .outputs
            .get(&OutputId::Command(term(), ENTRY))?
            .selected()?;
        Some(&self.text()[bytes])
    }

    /// The output's view on screen: the top of its scroll area and
    /// [`OUTPUT_MAX_H`] down.
    fn view(&self) -> Rect {
        let r = area(self.width);
        Rect::from_min_size(pos2(r.left(), r.top() + 4.0), vec2(r.width(), OUTPUT_MAX_H))
    }

    /// Where byte `at` of the text is drawn in `out` (the middle of the
    /// cursor before it), if its chunk is drawn and it is in the view.
    fn pos_of(&self, out: &FullOutput, at: usize) -> Option<Pos2> {
        let all = self.text();
        let (chunks, _) = split(all);
        let chunk = chunks
            .iter()
            .find(|c| c.bytes.start <= at && at <= c.bytes.end)?;
        let part = &all[chunk.bytes.clone()];
        let shape = shapes(out).into_iter().find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == part => Some(t),
            _ => None,
        })?;
        let ci = part[..at - chunk.bytes.start].chars().count();
        let pos = shape.pos
            + shape
                .galley
                .pos_from_cursor(CCursor::new(ci))
                .center()
                .to_vec2();
        self.view().contains(pos).then_some(pos)
    }

    /// A line's first byte drawn in the view, well inside it, and its y.
    fn line_in_view(&self, out: &FullOutput) -> (usize, f32) {
        let all = self.text();
        let (chunks, _) = split(all);
        let view = self.view().shrink2(vec2(0.0, 60.0));
        for t in drawn_chunks(out, all) {
            let Some(c) = chunks
                .iter()
                .find(|c| &all[c.bytes.clone()] == t.galley.text())
            else {
                continue;
            };
            for (i, _) in all[c.bytes.clone()].match_indices('\n') {
                let at = c.bytes.start + i + 1;
                if let Some(p) = self.pos_of(out, at)
                    && view.contains(p)
                {
                    return (at, p.y);
                }
            }
        }
        panic!("a line starts in the view");
    }

    /// The byte where the line starting `prefix` starts.
    fn line_start(&self, prefix: &str) -> usize {
        self.text().find(prefix).expect("the line is in the text")
    }

    /// The byte where the line starting `prefix` ends (before its newline).
    fn line_end(&self, prefix: &str) -> usize {
        let start = self.line_start(prefix);
        start
            + self.text()[start..]
                .find('\n')
                .unwrap_or(self.text().len() - start)
    }
}

/// A context with the chrome's fonts and style at `ppp`.
fn styled(ppp: f32) -> Context {
    let ctx = Context::default();
    crate::chrome::install_fonts(&ctx);
    crate::chrome::apply_style(&ctx, &colors());
    ctx.set_pixels_per_point(ppp);
    ctx
}

fn input(time: f64, events: &[Event]) -> RawInput {
    RawInput {
        screen_rect: Some(window(600.0, 700.0)),
        time: Some(time),
        events: events.to_vec(),
        focused: true,
        ..RawInput::default()
    }
}

/// The drawn texts that are chunks of `all`, top to bottom.
fn drawn_chunks<'a>(out: &'a FullOutput, all: &str) -> Vec<&'a egui::epaint::TextShape> {
    let (chunks, _) = split(all);
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t)
                if chunks
                    .iter()
                    .any(|c| !c.bytes.is_empty() && t.galley.text() == &all[c.bytes.clone()]) =>
            {
                Some(t)
            }
            _ => None,
        })
        .collect()
}

/// The clipboard commands of `out`.
fn copied(out: &FullOutput) -> Vec<&OutputCommand> {
    out.platform_output.commands.iter().collect()
}

/// `all` at 560 points wide, scrolled so that the end of its first chunk is
/// in the middle of the view, and that frame.
fn at_join(all: &str) -> (Out, FullOutput) {
    let mut o = Out::new(Some(all), 560.0, 1.0);
    let out = o.frame(&[]);
    let h = drawn_chunks(&out, all)[0].galley.size().y;
    let out = o.wheel(-(h - OUTPUT_MAX_H / 2.0));
    assert_eq!(drawn_chunks(&out, all).len(), 2, "two chunks in view");
    (o, out)
}

/// A drag from byte `from` to byte `to` (both in view in `out`), released,
/// which selects exactly the bytes between them; returns the next frame.
fn drag_select(o: &mut Out, out: &FullOutput, from: usize, to: usize) -> FullOutput {
    let start = o.pos_of(out, from).expect("the start in view");
    let end = o.pos_of(out, to).expect("the end in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    o.frame(&[Event::PointerMoved(end)]);
    o.frame(&[primary(end, false)]);
    assert_eq!(o.selected(), Some(&o.text()[from.min(to)..from.max(to)]));
    o.frame(&[])
}

/// A line of `n` bytes of words.
fn words(n: usize) -> String {
    let mut s = String::new();
    let mut k = 0;
    while s.len() < n {
        write!(
            s,
            "--extern crate_{k}=/target/debug/deps/libcrate_{k}.rlib "
        )
        .expect("a String takes it");
        k += 1;
    }
    s.truncate(n);
    s
}

mod edge_scroll;
mod gaps;
mod layout;
mod selection;
