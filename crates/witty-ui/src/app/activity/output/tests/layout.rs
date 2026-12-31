//! How an output lays out: its chunks, wrapping, scrolling and height.

use super::*;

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
        .fill(colors().field)
        .inner_margin(Margin::same(4))
        .corner_radius(CornerRadius::same(2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ScrollArea::vertical()
                .id_salt(("witty-activity-output", term().0, ENTRY))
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
    let estimated = o
        .outputs
        .content_height(OutputId::Command(term(), ENTRY))
        .expect("drawn");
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
    let height = o
        .outputs
        .content_height(OutputId::Command(term(), ENTRY))
        .expect("drawn");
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
