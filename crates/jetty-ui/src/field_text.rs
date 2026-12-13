//! A painted field's text with the input method's preedit after it: one
//! egui `LayoutJob`, so the preedit is drawn in the field's own font, as the
//! text it becomes on commit. The preedit is underlined and the range the
//! input method is converting has a background (the grid draws it inverse,
//! ADR-0025); the caret sits at the end of that range, else at the end.

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Stroke};

use crate::ime::Preedit;

/// `shown` (the field's text, or the part of it shown), then the preedit
/// `p`, without its control characters, in `format`; `caret` (a caret
/// glyph), when given, goes at the caret. Returns the job and the caret's
/// char index in it (the glyph's own index when there is one).
pub(crate) fn job(
    shown: &str,
    p: Option<&Preedit>,
    caret: Option<&str>,
    format: &TextFormat,
    active_bg: Color32,
) -> (LayoutJob, usize) {
    let mut job = LayoutJob::default();
    if !shown.is_empty() {
        job.append(shown, 0.0, format.clone());
    }
    let mut at = shown.chars().count();
    let Some(p) = p else {
        if let Some(glyph) = caret {
            job.append(glyph, 0.0, format.clone());
        }
        return (job, at);
    };
    let underlined = TextFormat {
        underline: Stroke::new(1.0, format.color),
        ..format.clone()
    };
    let active_format = TextFormat {
        background: active_bg,
        ..underlined.clone()
    };
    let active = p.active.clone().filter(|r| r.start < r.end);
    // The char index the caret sits before: the end of the active range
    // (or the caret the input method gave), else the end.
    let caret_char = p.active.as_ref().map_or(usize::MAX, |r| r.end);
    let mut caret_at = None;
    let mut run = String::new();
    let mut run_active = false;
    for (i, ch) in p.text.chars().enumerate() {
        if i == caret_char {
            flush(&mut job, &mut run, run_active, &underlined, &active_format);
            caret_at = Some(at);
            if let Some(glyph) = caret {
                job.append(glyph, 0.0, format.clone());
                at += glyph.chars().count();
            }
        }
        if ch.is_control() {
            continue;
        }
        let in_active = active.as_ref().is_some_and(|r| r.contains(&i));
        if in_active != run_active {
            flush(&mut job, &mut run, run_active, &underlined, &active_format);
            run_active = in_active;
        }
        run.push(ch);
        at += 1;
    }
    flush(&mut job, &mut run, run_active, &underlined, &active_format);
    let caret_at = caret_at.unwrap_or_else(|| {
        if let Some(glyph) = caret {
            job.append(glyph, 0.0, format.clone());
        }
        at
    });
    (job, caret_at)
}

/// Appends the preedit's `run` (active or not) and empties it.
fn flush(job: &mut LayoutJob, run: &mut String, active: bool, plain: &TextFormat, on: &TextFormat) {
    if run.is_empty() {
        return;
    }
    job.append(run, 0.0, if active { on.clone() } else { plain.clone() });
    run.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    const BG: Color32 = Color32::BLUE;

    fn format() -> TextFormat {
        TextFormat {
            color: Color32::WHITE,
            ..TextFormat::default()
        }
    }

    fn preedit(text: &str, active: Option<std::ops::Range<usize>>) -> Preedit {
        Preedit {
            text: text.to_owned(),
            active,
        }
    }

    /// Each section's text, and whether it is underlined and on the
    /// active background.
    fn sections(job: &LayoutJob) -> Vec<(&str, bool, bool)> {
        job.sections
            .iter()
            .map(|s| {
                (
                    &job.text[s.byte_range.start.0..s.byte_range.end.0],
                    s.format.underline != Stroke::NONE,
                    s.format.background == BG,
                )
            })
            .collect()
    }

    #[test]
    fn without_a_preedit_the_caret_ends_the_text() {
        let (j, caret) = job("ab", None, Some("|"), &format(), BG);
        assert_eq!(j.text, "ab|");
        assert_eq!(caret, 2, "the glyph's own index");
        let (j, caret) = job("ab", None, None, &format(), BG);
        assert_eq!((j.text.as_str(), caret), ("ab", 2));
    }

    #[test]
    fn the_preedit_follows_the_text_underlined() {
        let (j, caret) = job("a", Some(&preedit("ni", None)), None, &format(), BG);
        assert_eq!(sections(&j), [("a", false, false), ("ni", true, false)]);
        assert_eq!(caret, 3, "after the preedit");
    }

    #[test]
    fn the_caret_sits_at_the_end_of_the_active_range() {
        // "你好" being converted, then "ma" typed after it: the caret is
        // after the converted range.
        let p = preedit("你好ma", Some(0..2));
        let (j, caret) = job("q", Some(&p), Some("|"), &format(), BG);
        assert_eq!(j.text, "q你好|ma");
        assert_eq!(
            sections(&j),
            [
                ("q", false, false),
                ("你好", true, true),
                ("|", false, false),
                ("ma", true, false),
            ]
        );
        assert_eq!(caret, 3);
        // An empty range is only a caret.
        let p = preedit("abc", Some(1..1));
        let (j, caret) = job("", Some(&p), None, &format(), BG);
        assert_eq!(sections(&j), [("abc", true, false)]);
        assert_eq!(caret, 1);
    }

    #[test]
    fn control_characters_in_a_preedit_are_not_drawn() {
        let (j, caret) = job("", Some(&preedit("a\nb", None)), Some("|"), &format(), BG);
        assert_eq!(j.text, "ab|");
        assert_eq!(caret, 2);
    }
}
