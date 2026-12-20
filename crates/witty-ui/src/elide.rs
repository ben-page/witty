//! Cutting a line of text to a width: tab titles in points, names from the
//! server in terminal columns. Pure: the caller gives each character's width.
//!
//! A cut keeps whole clusters only. A cluster is a character and the
//! zero-width characters after it (combining marks, variation selectors,
//! joiners: those [`unicode_width`] gives no columns), so a cut never strands
//! a mark or leaves a letter without its accent. A zero-width joiner (ZWJ)
//! also joins the character after it, so a ZWJ sequence (👩‍👩‍👧) is one
//! cluster: it is kept whole or dropped whole, and the kept text never ends
//! with a dangling joiner. Zero-width characters at the start of the text
//! are a cluster of their own. Spacing marks (which take a column) and
//! regional-indicator pairs (flags) are not joined: they are characters a
//! cut may separate.

use std::borrow::Cow;

use unicode_width::UnicodeWidthChar;

/// The most terminal columns a name from the server takes where it is
/// listed: the menus' lists, the palette's rows, the workspace picker's list
/// and the Quit All text. (The workspace picker's button cuts the name by
/// width.)
pub(crate) const NAME_COLUMNS: f32 = 48.0;

/// The most terminal columns a closed session's folder takes in a menu: the
/// end of the path, which tells folders apart.
pub(crate) const FOLDER_COLUMNS: f32 = 32.0;

/// What a cut ends with.
const ELLIPSIS: char = '…';

/// The zero-width joiner, which joins the characters on either side of it.
const ZWJ: char = '\u{200D}';

/// The terminal columns `c` takes (a control character takes none).
#[must_use]
pub(crate) fn columns(c: char) -> f32 {
    match c.width() {
        Some(2) => 2.0,
        Some(1) => 1.0,
        _ => 0.0,
    }
}

/// Whether `c` belongs to the character before it: it takes no columns.
pub(crate) fn zero_width(c: char) -> bool {
    c.width() == Some(0)
}

/// Where a cut of a text falls.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Cut {
    /// The whole text fits.
    Fits,
    /// The text is cut after this many bytes, then the ellipsis.
    At(usize),
    /// Not even the ellipsis fits.
    Nothing,
}

/// Where `text` is cut to fit `max`, each character `width_of` wide.
/// Measures no further than the first cluster past `max`.
fn cut(text: &str, max: f32, width_of: impl Fn(char) -> f32) -> Cut {
    let ellipsis = width_of(ELLIPSIS);
    let budget = max - ellipsis;
    let mut used = 0.0;
    let mut keep = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        used += width_of(c);
        let mut last = c;
        while let Some(&(_, next)) = chars.peek() {
            if !(zero_width(next) || last == ZWJ) {
                break;
            }
            used += width_of(next);
            last = next;
            chars.next();
        }
        if used > max {
            return if max < ellipsis {
                Cut::Nothing
            } else {
                Cut::At(keep)
            };
        }
        if used <= budget {
            keep = chars.peek().map_or(text.len(), |&(i, _)| i);
        }
    }
    Cut::Fits
}

/// Appends `text` to `out`, cut to fit `max` with each character `width_of`
/// wide: whole clusters (see the module doc) up to `max`, or, when they do
/// not all fit, as many as fit followed by "…", the "…" counted within
/// `max`. When not even "…" fits, nothing is appended. `out` is not
/// cleared: the caller clears it to reuse its capacity. Returns whether some
/// of `text` was left out, for a caller that needs to know (see
/// [`Short::cut`]).
pub(crate) fn elide_into(
    text: &str,
    max: f32,
    width_of: impl Fn(char) -> f32,
    out: &mut String,
) -> bool {
    let cut = cut(text, max, width_of);
    push_cut(text, cut, out);
    cut != Cut::Fits
}

/// Appends `text` to `out` cut as `cut` says.
fn push_cut(text: &str, cut: Cut, out: &mut String) {
    match cut {
        Cut::Fits => out.push_str(text),
        Cut::At(end) => {
            out.push_str(&text[..end]);
            out.push(ELLIPSIS);
        }
        Cut::Nothing => {}
    }
}

/// A text as a list shows it, and whether that is all of it. `cut` is the
/// cutting function's own answer: a text may be owned without being cut (a
/// label made of it), so never tell a cut from `text`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Short<'a> {
    /// The text to show.
    pub text: Cow<'a, str>,
    /// Whether some of the whole text is left out of `text`.
    pub cut: bool,
}

impl<'a> Short<'a> {
    /// `text`, all of it.
    pub(crate) fn whole(text: &'a str) -> Self {
        Self {
            text: Cow::Borrowed(text),
            cut: false,
        }
    }
}

/// `name` cut to [`NAME_COLUMNS`] terminal columns (see [`elide_into`]);
/// borrowed when it fits, as nearly every name does.
#[must_use]
pub(crate) fn short_name(name: &str) -> Short<'_> {
    match cut(name, NAME_COLUMNS, columns) {
        Cut::Fits => Short::whole(name),
        cut => {
            let mut out = String::new();
            push_cut(name, cut, &mut out);
            Short {
                text: Cow::Owned(out),
                cut: true,
            }
        }
    }
}

/// `path` cut from the left to [`FOLDER_COLUMNS`] terminal columns: the end
/// is kept, after a leading "…" counted within the columns. Whole clusters
/// only (see the module doc); borrowed when it fits.
#[must_use]
pub(crate) fn cut_folder_left(path: &str) -> Short<'_> {
    cut_path_left(path, FOLDER_COLUMNS, columns)
}

/// Keep the end of a path within the caller's width, including the leading ellipsis.
pub(crate) fn cut_path_left(path: &str, max: f32, width: impl Fn(char) -> f32) -> Short<'_> {
    let total: f32 = path.chars().map(&width).sum();
    if total <= max {
        return Short::whole(path);
    }
    let budget = max - width(ELLIPSIS);
    if budget < 0.0 {
        return Short {
            text: Cow::Borrowed(""),
            cut: true,
        };
    }
    // Where each cluster starts, and how wide it is.
    let mut clusters: Vec<(usize, f32)> = Vec::new();
    let mut last = ZWJ;
    for (i, c) in path.char_indices() {
        match clusters.last_mut() {
            Some(cluster) if zero_width(c) || last == ZWJ => cluster.1 += width(c),
            _ => clusters.push((i, width(c))),
        }
        last = c;
    }
    let mut used = 0.0;
    let mut start = path.len();
    for &(i, w) in clusters.iter().rev() {
        used += w;
        if used > budget {
            break;
        }
        start = i;
    }
    Short {
        text: Cow::Owned(format!("{ELLIPSIS}{}", &path[start..])),
        cut: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Terminal columns, the width the names are cut by.
    fn cols(c: char) -> f32 {
        columns(c)
    }

    /// Every character one unit wide, zero-width ones included: a font that
    /// gives a combining mark or a joiner an advance.
    fn ones(_: char) -> f32 {
        1.0
    }

    fn elide(text: &str, max: f32, width_of: impl Fn(char) -> f32) -> String {
        let mut out = String::new();
        elide_into(text, max, width_of, &mut out);
        out
    }

    #[test]
    fn a_combining_mark_stays_with_its_letter() {
        let text = "abcde\u{301}fgh";
        assert_eq!(elide(text, 6.0, cols), "abcde\u{301}…");
        assert_eq!(elide(text, 5.0, cols), "abcd…");
        // A font that gives the mark an advance: the cut falls before the
        // pair, not between its two characters.
        assert_eq!(elide(text, 6.0, ones), "abcd…");
        assert_eq!(elide(text, 7.0, ones), "abcde\u{301}…");
    }

    #[test]
    fn a_zwj_sequence_is_kept_or_dropped_whole() {
        let family = "👩\u{200D}👩\u{200D}👧";
        let text = format!("ab{family}cd");
        // 2 + 6 + 2 columns.
        for max in 3..=8 {
            #[allow(clippy::cast_precision_loss)] // test: small counts
            let got = elide(&text, max as f32, cols);
            assert_eq!(got, "ab…", "max {max}");
        }
        assert_eq!(elide(&text, 9.0, cols), format!("ab{family}…"));
        assert_eq!(elide(&text, 10.0, cols), text);
        for max in 1..12 {
            #[allow(clippy::cast_precision_loss)] // test: small counts
            let got = elide(&text, max as f32, ones);
            let kept = got.trim_end_matches('…');
            assert!(
                kept == "ab"
                    || kept == "a"
                    || kept.is_empty()
                    || kept.ends_with(family)
                    || got == text,
                "max {max}: {got:?}"
            );
            assert!(!kept.ends_with('\u{200D}'), "max {max}: {got:?}");
        }
    }

    #[test]
    fn a_title_of_only_combining_marks_is_never_split() {
        let marks = "\u{301}\u{302}\u{303}";
        assert_eq!(elide(marks, 0.0, cols), marks, "no columns: it fits");
        assert_eq!(elide(marks, 2.0, ones), "…");
        assert_eq!(elide(marks, 3.0, ones), marks);
    }

    #[test]
    fn a_double_width_character_is_not_halved() {
        let text = "中文字幕";
        assert_eq!(elide(text, 5.0, cols), "中文…");
        assert_eq!(elide(text, 4.0, cols), "中…");
        assert_eq!(elide(text, 8.0, cols), text);
    }

    #[test]
    fn an_exact_fit_is_not_cut() {
        assert_eq!(elide("abcdef", 6.0, cols), "abcdef");
        assert_eq!(elide("abcdefg", 6.0, cols), "abcde…");
    }

    #[test]
    fn an_empty_title_stays_empty() {
        assert_eq!(elide("", 5.0, cols), "");
        assert_eq!(elide("", 0.0, cols), "");
    }

    #[test]
    fn a_width_smaller_than_the_ellipsis_shows_nothing() {
        assert_eq!(elide("abc", 0.5, cols), "");
        assert_eq!(elide("abc", 0.0, cols), "");
        assert_eq!(elide("abc", 1.0, cols), "…", "the ellipsis alone fits");
    }

    #[test]
    fn the_text_is_appended() {
        let mut out = String::from("Go: ");
        elide_into("abcdefg", 6.0, cols, &mut out);
        assert_eq!(out, "Go: abcde…");
    }

    #[test]
    fn a_name_that_fits_is_borrowed_and_a_long_one_cut_to_its_columns() {
        assert!(matches!(short_name("notes").text, Cow::Borrowed("notes")));
        let exact = "n".repeat(48);
        assert!(matches!(short_name(&exact).text, Cow::Borrowed(_)));
        let wide = "中".repeat(40);
        let cut = short_name(&wide).text;
        assert_eq!(cut, format!("{}…", "中".repeat(23)));
        let w: f32 = cut.chars().map(columns).sum();
        assert!(w <= NAME_COLUMNS, "{w}");
    }

    fn folder_width(s: &str) -> f32 {
        s.chars().map(columns).sum()
    }

    #[test]
    fn a_folder_that_fits_is_borrowed_and_a_long_one_keeps_its_end() {
        assert!(matches!(
            cut_folder_left("/tmp").text,
            Cow::Borrowed("/tmp")
        ));
        let exact = "f".repeat(32);
        assert!(matches!(cut_folder_left(&exact).text, Cow::Borrowed(_)));
        let over = format!("x{}", "f".repeat(32));
        assert_eq!(cut_folder_left(&over).text, format!("…{}", "f".repeat(31)));
        let deep = format!("/home/{}/project", "d".repeat(40));
        let cut = cut_folder_left(&deep).text;
        assert!(cut.starts_with('…') && cut.ends_with("/project"), "{cut}");
        assert_eq!(folder_width(&cut), FOLDER_COLUMNS);
    }

    #[test]
    fn a_cut_says_so_from_one_column_past_the_limit() {
        for (text, columns_of, cut) in [
            ("n".repeat(48), 48, false),
            ("n".repeat(49), 49, true),
            ("中".repeat(24), 48, false),
            (format!("{}n", "中".repeat(24)), 49, true),
            (format!("{}\u{301}", "n".repeat(48)), 48, false),
            ("…".repeat(48), 48, false),
        ] {
            assert_eq!(short_name(&text).cut, cut, "a name {columns_of} wide");
        }
        for (text, columns_of, cut) in [
            (String::new(), 0, false),
            ("f".repeat(32), 32, false),
            ("f".repeat(33), 33, true),
            ("中".repeat(16), 32, false),
            (format!("{}f", "中".repeat(16)), 33, true),
            (format!("…{}", "f".repeat(31)), 32, false),
        ] {
            assert_eq!(
                cut_folder_left(&text).cut,
                cut,
                "a folder {columns_of} wide"
            );
        }
    }

    #[test]
    fn a_folder_cut_from_the_left_does_not_halve_a_wide_character() {
        let wide = "中".repeat(20);
        // 31 columns left for text: 15 wide characters (30 columns).
        assert_eq!(cut_folder_left(&wide).text, format!("…{}", "中".repeat(15)));
    }

    #[test]
    fn a_folder_cut_from_the_left_keeps_a_zwj_sequence_whole() {
        let family = "👩\u{200D}👩\u{200D}👧";
        // 6 columns of family; the cut falls inside it for 26 + 6 + 1.
        let text = format!("{}{family}{}", "a".repeat(10), "b".repeat(25));
        let got = cut_folder_left(&text).text;
        assert_eq!(got, format!("…{family}{}", "b".repeat(25)));
        let text = format!("{}{family}{}", "a".repeat(10), "b".repeat(26));
        let got = cut_folder_left(&text).text;
        assert_eq!(got, format!("…{}", "b".repeat(26)));
        assert!(!got.contains('\u{200D}'));
    }

    #[test]
    fn a_folder_cut_from_the_left_keeps_a_mark_with_its_letter() {
        let text = format!("{}e\u{301}{}", "a".repeat(10), "b".repeat(31));
        assert_eq!(cut_folder_left(&text).text, format!("…{}", "b".repeat(31)));
        let text = format!("{}e\u{301}{}", "a".repeat(10), "b".repeat(30));
        assert_eq!(
            cut_folder_left(&text).text,
            format!("…e\u{301}{}", "b".repeat(30))
        );
    }
}
