//! An expanded row's output drawn alone, in a context with the chrome's fonts
//! and style, driven by egui input events: what it lays out, what it shows,
//! how far it scrolls, and what a selection copies.

use std::fmt::Write as _;

use egui::text::CCursor;
use egui::{
    Align, Context, Event, FullOutput, Galley, Layout, Modifiers, MouseWheelSource, MouseWheelUnit,
    OutputCommand, PointerButton, Pos2, RawInput, Rect, Shape, TextStyle, TouchPhase, UiBuilder,
    pos2, vec2,
};
use jetty_protocol::{ActivityEntryView, TerminalId};

use super::super::{PanelFrame, PanelOutcome};
use super::chunks::{CHUNK_BYTES, CUT_LOOK_BACK, LINE_CUT_BYTES, split};
use super::*;
use crate::activity::RowView;
use crate::app::galley_cache::AtlasState;
use crate::app::test_support::{shapes, text, window};
use crate::test_events::{button, primary};

/// The entry whose output is drawn.
const ENTRY: u64 = 3;

fn term() -> TerminalId {
    TerminalId::from(1)
}

/// The chrome's colours for the default scheme.
fn colors() -> crate::chrome::ChromeColors {
    crate::chrome::chrome_colors(&jetty_config::Settings::default().colors)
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
        }
    }

    /// One frame, a tenth of a second after the last, with `events`.
    fn frame(&mut self, events: &[Event]) -> FullOutput {
        self.time += 0.1;
        let raw = input(self.time, events);
        let Self {
            ctx,
            outputs,
            entry,
            text,
            truncated,
            width,
            ..
        } = self;
        let mut out = ctx.run_ui(raw, |ui| {
            outputs.begin_frame(|| AtlasState::of(ui), true);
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
                        out: PanelOutcome::default(),
                    };
                    output_ui(ui, row, &mono, &mut f);
                },
            );
            outputs.end_frame(|| AtlasState::of(ui));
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

#[test]
fn chunks_are_whole_lines_that_cover_the_text() {
    let unbroken = "x".repeat(2 * LINE_CUT_BYTES + 17);
    let multi = "é".repeat(LINE_CUT_BYTES);
    let worded = words(2 * LINE_CUT_BYTES + 300);
    for text in [
        lines(500, 9),
        format!("short\n{}\nend\n", words(3 * CHUNK_BYTES)),
        format!("short\n{unbroken}\nend\n"),
        format!("{multi}\n"),
        format!("{worded}\nend"),
        "\n\n\n".to_owned(),
        "one line, no newline".to_owned(),
    ] {
        let (chunks, line_chars) = split(&text);
        let mut at = 0;
        let mut lines_seen = 0;
        for (i, c) in chunks.iter().enumerate() {
            assert_eq!(c.lines.start, lines_seen, "chunk {i}'s lines follow on");
            lines_seen = c.lines.end;
            let part = &text[c.bytes.clone()];
            // Whole lines up to a chunk's size, or one line up to the cut.
            if c.lines.len() > 1 {
                assert!(
                    part.len() <= CHUNK_BYTES,
                    "chunk {i} is {} bytes",
                    part.len()
                );
            } else {
                assert!(
                    part.len() <= LINE_CUT_BYTES,
                    "chunk {i} is {} bytes",
                    part.len()
                );
            }
            let chars: u32 = line_chars[c.lines.clone()].iter().sum();
            assert_eq!(
                chars as usize,
                part.chars().count() - part.matches('\n').count(),
                "chunk {i}'s line lengths"
            );
            assert_eq!(c.lines.len(), part.matches('\n').count() + 1);
            // A chunk follows the newline that ends the last one, or cuts a
            // line longer than the cut: after a space when one is near.
            if i == 0 {
                assert_eq!(c.bytes.start, 0, "the first chunk starts the text");
            } else if c.bytes.start == at + 1 {
                assert_eq!(&text[at..=at], "\n", "chunk {i} starts after a newline");
            } else {
                assert_eq!(c.bytes.start, at, "chunk {i} starts where the last ended");
                let before = &text[chunks[i - 1].bytes.clone()];
                assert!(before.len() > LINE_CUT_BYTES - CUT_LOOK_BACK, "chunk {i}");
                if before.contains(' ') {
                    assert!(before.ends_with(' '), "chunk {i} is cut after a space");
                }
            }
            at = c.bytes.end;
        }
        assert_eq!(at, text.len(), "the chunks reach the end");
        assert_eq!(lines_seen, line_chars.len());
    }
}

/// The output as it was drawn: one label of the whole text, laid out whole.
fn label_output(ui: &mut egui::Ui, text: &str, mono: &FontId) {
    Frame::new()
        .fill(ui.visuals().text_edit_bg_color())
        .inner_margin(Margin::same(4))
        .corner_radius(CornerRadius::same(2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt(("jetty-activity-output", term().0, ENTRY))
                .max_height(OUTPUT_MAX_H)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let color = ui.visuals().text_color();
                    let galley = ui.painter().layout(
                        text.to_owned(),
                        mono.clone(),
                        color,
                        ui.available_width(),
                    );
                    ui.add(egui::Label::new(galley).selectable(true));
                });
        });
    ui.add_space(2.0);
}

#[test]
fn a_short_output_draws_as_the_whole_label_did() {
    let short = "warning: unused variable `x`\n  --> src/main.rs:3:9\n\nerror: \
                 a line long enough to wrap at the narrower widths, in words of its own\nend\n";
    for ppp in [1.0, 1.25, 1.5] {
        for width in [360.0, 180.0] {
            let mut new = Out::new(Some(short), width, ppp);
            let old = styled(ppp);
            for k in 0..3 {
                let time = 0.1 * f64::from(k + 1);
                let mine = new.frame(&[]);
                let mut wanted = old.run_ui(input(time, &[]), |ui| {
                    let rect = area(width);
                    ui.scope_builder(
                        UiBuilder::new()
                            .max_rect(rect)
                            .layout(Layout::top_down(Align::Min)),
                        |ui| {
                            ui.set_clip_rect(rect);
                            let mono = TextStyle::Monospace.resolve(ui.style());
                            label_output(ui, short, &mono);
                        },
                    );
                });
                // No renderer takes the font atlas: its updates are dropped.
                wanted.textures_delta.clear();
                let drawn = |o: &FullOutput| -> Vec<String> {
                    shapes(o).iter().map(|s| format!("{s:?}")).collect()
                };
                let (mine, wanted) = (drawn(&mine), drawn(&wanted));
                let first = mine.iter().zip(&wanted).position(|(a, b)| a != b);
                assert!(
                    mine == wanted,
                    "ppp {ppp}, width {width}, frame {k}: {} shapes drawn, {} wanted; first difference at {first:?}:\n{:?}\nwanted\n{:?}",
                    mine.len(),
                    wanted.len(),
                    first.and_then(|i| mine.get(i)),
                    first.and_then(|i| wanted.get(i)),
                );
            }
        }
    }
}

#[test]
fn a_line_of_a_few_kib_wraps_as_in_the_whole_text() {
    let long = words(3 * CHUNK_BYTES + 100);
    let all = format!("{}{long}\n{}", lines(60, 3), lines(60, 3));
    let mut o = Out::new(Some(&all), 300.0, 1.25);
    let at = o.line_start("--extern crate_0=");
    let mut out = o.frame(&[]);
    for _ in 0..100 {
        if o.pos_of(&out, at).is_some() {
            break;
        }
        out = o.wheel(-100.0);
    }
    assert!(o.pos_of(&out, at).is_some(), "the long line is in view");
    let shape = drawn_chunks(&out, &all)
        .into_iter()
        .find(|t| t.galley.text().starts_with("--extern crate_0="))
        .expect("the long line's chunk is drawn");
    assert_eq!(shape.galley.text(), long, "the line is one chunk");
    // Its rows are the whole text's rows of that line (a paragraph is laid
    // out on its own).
    let mono = TextStyle::Monospace.resolve(&o.ctx.global_style());
    let wrap = shape.galley.job.wrap.max_width;
    let whole = o
        .ctx
        .fonts_mut(|f| f.layout(long.clone(), mono, egui::Color32::WHITE, wrap));
    let rows = |g: &Galley| -> Vec<(String, Rect)> {
        g.rows.iter().map(|r| (r.row.text(), r.rect())).collect()
    };
    assert!(whole.rows.len() > 10, "the line wraps");
    assert_eq!(rows(&shape.galley), rows(&whole));
}

#[test]
fn text_in_view_stays_put_while_heights_above_it_are_corrected() {
    let all = lines(3000, 9);
    let mut o = Out::new(Some(&all), 300.0, 1.0);
    o.frame(&[]);
    o.wheel(-60_000.0);
    // A new width: every height above the view is an estimate again.
    o.width = 262.0;
    o.frame(&[]);
    let mut out = o.frame(&[]);
    let mut checked = 0;
    for step in 0..40 {
        let (at, y) = o.line_in_view(&out);
        out = o.wheel(37.0);
        if let Some(p) = o.pos_of(&out, at) {
            assert!(
                (p.y - (y + 37.0)).abs() < 0.5,
                "step {step}: a line at {y} moved to {}, not by the wheel's 37",
                p.y
            );
            checked += 1;
        }
    }
    assert!(checked > 30, "{checked} steps checked");
}

#[test]
fn a_press_beside_short_lines_selects_and_a_right_click_keeps_it() {
    let all = lines(400, 1);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    let from = o.line_start("line 00002");
    let to = o.line_end("line 00004");
    let start = o.pos_of(&out, from).expect("in view");
    let end = o.pos_of(&out, to).expect("in view");
    // Blank space right of the line's end, short of the scroll bar.
    let beside = pos2(o.view().right() - 40.0, end.y);
    assert!(beside.x > end.x + 100.0);
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    o.frame(&[Event::PointerMoved(beside)]);
    o.frame(&[primary(beside, false)]);
    let want = OutputCommand::CopyText(all[from..to].to_owned());
    assert_eq!(copied(&o.frame(&[Event::Copy])), [&want]);
    // A right-click on the text keeps the selection.
    let secondary = |pressed| button(start, PointerButton::Secondary, pressed, Modifiers::NONE);
    o.frame(&[Event::PointerMoved(start), secondary(true)]);
    o.frame(&[secondary(false)]);
    assert_eq!(copied(&o.frame(&[Event::Copy])), [&want]);
}

#[test]
fn the_anchor_is_the_first_chunk_in_view_that_was_laid_out() {
    let all = lines(3000, 9);
    let mut s = OutputState::new(OutputView {
        text: &all,
        truncated: false,
        fetch: 1,
    });
    assert!(s.heights.len() > 5, "{} chunks", s.heights.len());
    s.heights.fill(100.0);
    // The view starts 5 points above chunk 2: chunk 1, an estimate, has
    // only now scrolled into view; chunk 2 is the text drawn there before.
    let (top, bottom) = (195.0, 495.0);
    s.laid_out[2] = true;
    assert_eq!(s.anchor(top, bottom), Some((2, 200.0)));
    // Laid out, chunk 1 was drawn there too.
    s.laid_out[1] = true;
    assert_eq!(s.anchor(top, bottom), Some((1, 100.0)));
    // None in view laid out (a new width): the first in view.
    s.laid_out.fill(false);
    s.laid_out[5] = true;
    assert_eq!(s.anchor(top, bottom), Some((1, 100.0)));
}

#[test]
fn a_width_change_lays_out_only_the_chunks_in_view() {
    let all = lines(4000, 9);
    let (chunks, _) = split(&all);
    assert!(chunks.len() > 100, "{} chunks", chunks.len());
    let mut o = Out::new(Some(&all), 360.0, 1.0);
    o.frame(&[]);
    o.frame(&[]);
    // The text keeps clear of the scroll bar.
    let bar = o.ctx.global_style().spacing.scroll.allocated_width();
    for width in [350.0, 341.5, 300.0, 359.0] {
        o.width = width;
        let out = o.frame(&[]);
        let drawn = drawn_chunks(&out, &all);
        assert!(!drawn.is_empty(), "width {width}: the output is drawn");
        let laid_out = o.outputs.galleys();
        assert!(
            (1..=3).contains(&laid_out),
            "width {width}: {laid_out} chunks laid out, of {}",
            chunks.len()
        );
        for t in &drawn {
            assert!(
                (t.galley.job.wrap.max_width - (width - 8.0 - bar)).abs() < 1.0,
                "width {width}: drawn at {}",
                t.galley.job.wrap.max_width
            );
        }
    }
    // Scrolled into the middle, the same.
    o.wheel(-20_000.0);
    o.width = 333.0;
    o.frame(&[]);
    assert!((1..=3).contains(&o.outputs.galleys()));
}

#[test]
fn scrolling_to_the_end_shows_the_last_line() {
    let all = format!("{}the last line", lines(3000, 9));
    let mut o = Out::new(Some(&all), 360.0, 1.25);
    o.frame(&[]);
    let mut out = o.frame(&[]);
    for _ in 0..5 {
        if o.pos_of(&out, all.len()).is_some() {
            break;
        }
        out = o.wheel(-1_000_000.0);
    }
    let end = o.pos_of(&out, all.len()).expect("the end is drawn in view");
    let last = drawn_chunks(&out, &all)
        .into_iter()
        .find(|t| t.galley.text().ends_with("the last line"))
        .expect("the last chunk is drawn");
    // At the end of the view: the last row's bottom is the view's.
    let bottom = last.pos.y + last.galley.size().y;
    assert!(
        (bottom - o.view().bottom()).abs() < 1.0,
        "the last row ends at {bottom}, the view at {}",
        o.view().bottom()
    );
    assert!(end.y < o.view().bottom());
}

#[test]
fn the_content_height_tracks_the_text_once_laid_out() {
    let all = lines(400, 9);
    let mut o = Out::new(Some(&all), 300.0, 1.0);
    let out = o.frame(&[]);
    let wrap = drawn_chunks(&out, &all)[0].galley.job.wrap.max_width;
    let mono = TextStyle::Monospace.resolve(&o.ctx.global_style());
    let whole = o.ctx.fonts_mut(|f| {
        f.layout(all.clone(), mono, egui::Color32::WHITE, wrap)
            .size()
            .y
    });
    let estimated = o.outputs.content_height((term(), ENTRY)).expect("drawn");
    assert!(
        (estimated - whole).abs() < whole * 0.2,
        "estimated {estimated}, laid out {whole}"
    );
    // Through the whole text a view at a time: every chunk is laid out once.
    for _ in 0..200 {
        let out = o.wheel(-OUTPUT_MAX_H / 2.0);
        if o.pos_of(&out, all.len()).is_some() {
            break;
        }
    }
    let height = o.outputs.content_height((term(), ENTRY)).expect("drawn");
    assert!(
        (height - whole).abs() < 0.01,
        "the content is {height} high, the text laid out whole {whole}"
    );
    // The end is reached: the last line ends at the bottom of the view.
    let out = o.wheel(-1_000.0);
    let last = o.line_start("line 00399");
    assert!(o.pos_of(&out, last).is_some(), "the last line is in view");
}

#[test]
fn a_selection_across_two_chunks_copies_both_parts() {
    let all = lines(400, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    // Scroll the end of the first chunk to the middle of the view.
    let first = drawn_chunks(&out, &all)[0];
    let h = first.galley.size().y;
    let out = o.wheel(-(h - OUTPUT_MAX_H / 2.0));
    let (chunks, _) = split(&all);
    let boundary = chunks[0].bytes.end;
    let from = all[..boundary].rfind('\n').expect("two lines") + 1;
    let to = boundary + 1 + all[boundary + 1..].find('\n').expect("a line");
    let to = to + 1 + all[to + 1..].find('\n').expect("a line");
    let start = o
        .pos_of(&out, from)
        .expect("the first chunk's last line in view");
    let end = o
        .pos_of(&out, to)
        .expect("the second chunk's second line in view");
    assert_eq!(drawn_chunks(&out, &all).len(), 2, "two chunks in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    o.frame(&[Event::PointerMoved(pos2(
        start.x + 30.0,
        f32::midpoint(start.y, end.y),
    ))]);
    o.frame(&[Event::PointerMoved(end)]);
    let released = o.frame(&[primary(end, false)]);
    let want = all[from..to].to_owned();
    assert!(want.contains('\n'), "{want:?}");
    assert_eq!(
        copied(&released),
        [&OutputCommand::TextSelectionSettled(want.clone())],
        "the release sets the primary selection"
    );
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText(want.clone())]);
    // The selection is painted in both chunks.
    let painted = drawn_chunks(&out, &all)
        .iter()
        .filter(|t| {
            t.galley.rows.iter().any(|r| {
                r.visuals
                    .mesh
                    .vertices
                    .iter()
                    .any(|v| v.color == o.ctx.global_style().visuals.selection.bg_fill)
            })
        })
        .count();
    assert_eq!(painted, 2, "both chunks show the selection");
    // A press elsewhere ends it: a copy copies nothing.
    o.frame(&[
        Event::PointerMoved(pos2(5.0, 5.0)),
        primary(pos2(5.0, 5.0), true),
    ]);
    o.frame(&[primary(pos2(5.0, 5.0), false)]);
    assert_eq!(
        copied(&o.frame(&[Event::Copy])),
        Vec::<&OutputCommand>::new()
    );
}

#[test]
fn a_selection_whose_middle_is_scrolled_out_copies_all_of_it() {
    let all = lines(2000, 9);
    let mut o = Out::new(Some(&all), 360.0, 1.0);
    let out = o.frame(&[]);
    let from = o.line_start("line 00001");
    let start = o.pos_of(&out, from).expect("line 1 in view");
    o.frame(&[Event::PointerMoved(start), primary(start, true)]);
    // Held down, the pointer still: the wheel scrolls to the end.
    let wheel = |dy: f32| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: vec2(0.0, dy),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    };
    let last = o.line_start("line 01999");
    let mut end = None;
    for _ in 0..400 {
        let out = o.frame(&[wheel(-2_000.0)]);
        if let Some(p) = o.pos_of(&out, o.line_end("line 01999")) {
            end = Some(p);
            break;
        }
    }
    let end = end.expect("the last line comes into view");
    assert!(last > from + 100_000, "the middle is far out of view");
    o.frame(&[Event::PointerMoved(end)]);
    let out = o.frame(&[]);
    let end = o
        .pos_of(&out, o.line_end("line 01999"))
        .expect("the last line stays in view");
    o.frame(&[Event::PointerMoved(end)]);
    o.frame(&[primary(end, false)]);
    let out = o.frame(&[Event::Copy]);
    let want = all[from..o.line_end("line 01999")].to_owned();
    assert_eq!(copied(&out), [&OutputCommand::CopyText(want)]);
}

#[test]
fn a_double_click_selects_a_word_and_shift_extends() {
    let all = lines(50, 3);
    let mut o = Out::new(Some(&all), 560.0, 1.0);
    let out = o.frame(&[]);
    let word = o.line_start("line 00002") + "line 00002: Comp".len();
    let at = o.pos_of(&out, word).expect("in view");
    for _ in 0..2 {
        o.frame(&[Event::PointerMoved(at), primary(at, true)]);
        o.frame(&[primary(at, false)]);
    }
    let out = o.frame(&[Event::Copy]);
    assert_eq!(copied(&out), [&OutputCommand::CopyText("Compiling".into())]);
    // A shift-press extends it to the end of line 4.
    let to = o.line_end("line 00004");
    let end = o.pos_of(&out, to).expect("in view");
    // Long enough after the double-click that the press is not a third click.
    o.time += 1.0;
    let shift = Modifiers::SHIFT;
    o.frame(&[
        Event::ModifiersChanged(shift),
        Event::PointerMoved(end),
        button(end, PointerButton::Primary, true, shift),
    ]);
    o.frame(&[button(end, PointerButton::Primary, false, shift)]);
    o.frame(&[Event::ModifiersChanged(Modifiers::NONE)]);
    let from = o.line_start("line 00002") + "line 00002: ".len();
    let out = o.frame(&[Event::Copy]);
    assert_eq!(
        copied(&out),
        [&OutputCommand::CopyText(all[from..to].to_owned())]
    );
}

#[test]
fn loading_no_output_and_cut_short_are_shown() {
    let mut o = Out::new(None, 360.0, 1.0);
    text(&o.frame(&[]), "Loading…");
    let mut o = Out::new(Some(""), 360.0, 1.0);
    let out = o.frame(&[]);
    text(&out, "No output.");
    assert!(
        !shapes(&out)
            .iter()
            .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == "Output cut short.")),
        "a whole answer is not cut short"
    );
    let mut o = Out::new(Some("partial"), 360.0, 1.0);
    o.truncated = true;
    let out = o.frame(&[]);
    text(&out, "partial");
    text(&out, "Output cut short.");
    let mut o = Out::new(Some(""), 360.0, 1.0);
    o.truncated = true;
    let out = o.frame(&[]);
    text(&out, "No output.");
    text(&out, "Output cut short.");
}
