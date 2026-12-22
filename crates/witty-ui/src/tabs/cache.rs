//! What the tab bar caches between frames and what it measures: the short
//! titles and branch labels, their widths and the rows they fill, the split
//! of a tab's text room ([`split_room`]) and the row split itself
//! ([`tab_rows_into`]), both pure and tested. `wrap` adjusts widths to fit.

use egui::{Color32, FontId, TextStyle, Ui};
use witty_config::{RepoMarker, TAB_MAX_WIDTH_MIN, TabStyle};
use witty_protocol::{GitPageView, TabContentView, TabId, TabView};

use super::{
    CLOSE_GAP, CLOSE_INSET, CLOSE_S, DOT_W, GAP, MARK_GAP, MARK_W, PAD, TabBarCache, TabBarModel,
};
use crate::chrome;
use crate::context::TabDeco;
use crate::galley_cache::{AtlasState, atlas_was_reset};
use crate::new_button::{PINNED_W, button_width};
use crate::tab_drag::Bounds;

/// A tab's fixed parts, in points, its repo shown by `marker`: the padding
/// left of the status slot, the slot and its gap, the repo dot's room (dot
/// mode) and the close button with its gap and inset. The rest of the
/// longest tab holds the optional agent icon and text.
pub(super) const fn fixed_w(marker: RepoMarker) -> f32 {
    PAD + MARK_W + MARK_GAP + dot_w(marker) + CLOSE_GAP + CLOSE_S + CLOSE_INSET
}

/// The least text room a title keeps beside a branch label (when it needs
/// that much): the whole text room at the narrowest longest tab in dot mode,
/// so even there a tab shows a few characters of its title.
pub(super) const TITLE_FLOOR: f32 = TAB_MAX_WIDTH_MIN - fixed_w(RepoMarker::Dot);

/// How a tab's text room `budget` is shared between a title `title_w` wide
/// and a branch label `branch_w` wide (its `PAD / 2` lead included; 0
/// without a label): `(title room, label room)`. Both whole when they fit;
/// else a part at most half the budget keeps its width and the other gets
/// the rest; else each gets half. Then the title keeps at least
/// [`TITLE_FLOOR`] (no more than it needs or than the budget) and the label
/// gets what is left. A budget that is negative or not finite gives no
/// room.
pub(super) fn split_room(budget: f32, title_w: f32, branch_w: f32) -> (f32, f32) {
    if !(budget.is_finite() && budget >= 0.0) {
        return (0.0, 0.0);
    }
    let half = budget / 2.0;
    let title = if title_w + branch_w <= budget {
        return (title_w, branch_w);
    } else if title_w <= half {
        title_w
    } else if branch_w <= half {
        budget - branch_w
    } else {
        half
    };
    let title = title.max(title_w.min(TITLE_FLOOR).min(budget));
    (title, budget - title)
}

/// The width of `text`, each character `glyph` wide, as the cut counts it
/// ([`crate::elide::elide_into`]); it stops counting once past `past`, the
/// most a caller tells apart.
fn glyphs_width(text: &str, glyph: impl Fn(char) -> f32, past: f32) -> f32 {
    let mut w = 0.0;
    for c in text.chars() {
        w += glyph(c);
        if w > past {
            break;
        }
    }
    w
}

/// What every tab is cut and measured to fit ([`TabBarCache::refresh`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fit {
    /// The longest tab in effect, in points: the setting, or the row's
    /// width when narrower.
    pub(super) max_width: f32,
    /// How the tabs mark their repo, which sets the room a tab reserves.
    pub(super) marker: RepoMarker,
}

impl TabBarCache {
    /// Brings the titles, branch labels and widths up to date with `tabs`
    /// and the paths or branches in `labels`, each tab fitting `fit`: at most its `max_width` wide (the
    /// longest tab in effect) and reserving the room its `marker` takes (see
    /// [`tab_width`]). A tab's text room, `max_width` less [`fixed_w`] and its icon, is
    /// shared by [`split_room`], and the title and label are cut to their
    /// rooms. `font_key` is a hash of what a width depends on besides the
    /// text, the marker included (see [`font_hash`]); `measure` gives a
    /// text's width and `glyph` a character's (the text is cut by it), and
    /// both run only when something changed.
    /// Returns whether anything was recomputed.
    pub(super) fn refresh(
        &mut self,
        tabs: &[TabView],
        labels: Labels<'_, '_>,
        font_key: u64,
        fit: Fit,
        mut measure: impl FnMut(&str) -> f32,
        glyph: impl Fn(char) -> f32,
    ) -> bool {
        let Fit { max_width, marker } = fit;
        let same = self.font_key == font_key
            && self.max_width.to_bits() == max_width.to_bits()
            && self.key.len() == tabs.len()
            && self
                .key
                .iter()
                .zip(tabs)
                .enumerate()
                .all(|(i, (k, t))| *k == labels.text(i, t).key(t.id));
        if same {
            return false;
        }
        self.font_key = font_key;
        self.max_width = max_width;
        self.key.clear();
        self.key.extend(
            tabs.iter()
                .enumerate()
                .map(|(i, t)| labels.text(i, t).key(t.id)),
        );
        self.titles.resize_with(tabs.len(), String::new);
        self.branches.resize_with(tabs.len(), String::new);
        self.widths.clear();
        let budget = max_width - fixed_w(marker);
        let cuts = self.titles.iter_mut().zip(&mut self.branches);
        for (i, ((title, label), t)) in cuts.zip(tabs).enumerate() {
            let text = labels.text(i, t);
            let icon_w = text.icon_width();
            text.cut(budget - icon_w, &glyph, title, label);
            let label_w = if label.is_empty() {
                0.0
            } else {
                PAD / 2.0 + measure(label)
            };
            self.widths
                .push(tab_width(icon_w + measure(title) + label_w, marker).min(max_width + GAP));
        }
        true
    }
}

impl TabBarCache {
    /// Brings the cache up to date for a frame of `model` in `ui`: the
    /// titles and widths, and the rows in the room the new-tab buttons
    /// leave (Scroll style's beside the row, Wrap style's at the end of the
    /// bottom row) and the lead leaves (`lead`: its width and gap, or 0;
    /// Wrap style's at the start of row one, Scroll style's beside the
    /// row). Returns that room, and whether to scroll the active tab
    /// into view: only in the frame it becomes active, so a user who
    /// scrolls away from it is not pulled back.
    pub(super) fn prepare(
        &mut self,
        ui: &Ui,
        model: &TabBarModel<'_>,
        lead: f32,
    ) -> (Bounds, bool) {
        let full = ui.available_width().max(1.0);
        let wrap = model.style != TabStyle::Scroll;
        let (width, last_width, first_inset) = if wrap {
            (full, (full - PINNED_W).max(1.0), lead)
        } else {
            let w = (full - lead - button_width(ui) - super::scroll::PICKER_WIDTH).max(1.0);
            (w, w, 0.0)
        };
        let atlas = AtlasState::of(ui.ctx());
        if atlas_was_reset(self.atlas.as_ref(), &atlas) {
            // Other fonts may have come with it: nothing measured holds.
            self.key.clear();
        }
        self.atlas = Some(atlas);
        let measure = measure_font(ui.style());
        let spacing = ui.spacing().item_spacing.y;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        // Whole rows in the window.
        let visible_rows = ((model.max_height + spacing) / (super::TAB_H + spacing)) as usize;
        let font_key = font_hash(
            &measure,
            ui.ctx().pixels_per_point(),
            model.repo_marker,
            wrap.then_some((width, first_inset, visible_rows)),
        );
        // Any tab may land on the last row, so measure preferred widths
        // beside New. In Scroll a selected tab must fit between both arrows.
        let row = if wrap {
            (last_width - GAP).max(1.0)
        } else {
            let margin = if model.tabs.len() > 1 {
                2.0 * super::scroll::edge_width(width)
            } else {
                0.0
            };
            (width - margin - GAP).max(1.0)
        };
        let labels = Labels {
            decos: model.decos,
            home: model.facts.home,
            browser_path: model.browser_path,
            has_icon: &|tab| model.agent_icon(tab).is_some(),
        };
        let glyph = |c| char_width(ui, c, &measure);
        if self.refresh(
            model.tabs,
            labels,
            font_key,
            Fit {
                max_width: model.max_width.min(row),
                marker: model.repo_marker,
            },
            |t| text_width(ui, t, &measure),
            glyph,
        ) {
            if wrap {
                self.fit_wrap(model, labels, width, first_inset, visible_rows, glyph);
            } else {
                tab_rows_into(
                    &self.widths,
                    width,
                    last_width,
                    first_inset,
                    model.style,
                    &mut self.order,
                    &mut self.rows,
                );
            }
        }
        let active_id = model.tabs.get(model.active).map(|t| t.id);
        let reveal = self.shown_active != active_id;
        self.shown_active = active_id;
        let bounds = Bounds {
            width: if wrap && self.rows.len() > visible_rows {
                last_width
            } else {
                width
            },
            last_width,
            wrap,
            max_rows: self.rows.len().max(1),
            first_inset,
        };
        (bounds, reveal)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Labels<'a, 'icon> {
    pub decos: &'a [TabDeco],
    pub home: Option<&'a str>,
    pub has_icon: &'icon dyn Fn(&TabView) -> bool,
    pub browser_path: &'a dyn Fn(TabId) -> Option<&'a str>,
}

#[derive(Clone, Copy, Hash)]
enum TabText<'a> {
    Title(&'a str, Option<&'a str>, bool),
    Git(Option<&'a str>),
    File(Option<&'a str>, Option<&'a str>),
}

impl Labels<'_, '_> {
    fn text<'a>(&'a self, i: usize, tab: &'a TabView) -> TabText<'a> {
        let branch = self.decos.get(i).and_then(|d| d.branch.as_deref());
        if !tab.custom_title
            && let TabContentView::Git { folder, page, .. } = &tab.content
        {
            return if *page == GitPageView::Browser {
                TabText::File((self.browser_path)(tab.id).or(folder.as_deref()), self.home)
            } else {
                TabText::Git(branch)
            };
        }
        let title = if tab.title.is_empty() {
            EMPTY_TITLE
        } else {
            &tab.title
        };
        TabText::Title(title, branch, (self.has_icon)(tab))
    }
}

impl TabText<'_> {
    fn icon_width(self) -> f32 {
        if matches!(self, Self::Title(_, _, true)) {
            super::ICON_W
        } else {
            0.0
        }
    }

    fn cut(self, budget: f32, glyph: impl Fn(char) -> f32, title: &mut String, label: &mut String) {
        let TabText::Title(shown, branch, _) = self else {
            label.clear();
            self.git_title(budget, &glyph, title);
            return;
        };
        let title_w = glyphs_width(shown, &glyph, budget);
        let branch_w = branch.map_or(0.0, |b| PAD / 2.0 + glyphs_width(b, &glyph, budget));
        let (mut title_room, label_room) = split_room(budget, title_w, branch_w);
        label.clear();
        if let Some(b) = branch {
            crate::elide::elide_into(b, label_room - PAD / 2.0, &glyph, label);
            if label.is_empty() {
                // Not even "…" fits: the label goes, its room to the title.
                title_room = budget;
            }
        }
        short_title_into(shown, title_room, &glyph, title);
    }

    fn key(self, id: TabId) -> (TabId, usize, u64) {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut h);
        let len = match self {
            Self::Title(title, ..) => title.len(),
            Self::Git(value) | Self::File(value, _) => value.map_or(0, str::len),
        };
        (id, len, h.finish())
    }

    fn git_title(self, budget: f32, glyph: impl Fn(char) -> f32, title: &mut String) {
        let (name, value) = match self {
            Self::File(path, _) => ("Files", path),
            Self::Git(branch) => ("Git", branch),
            Self::Title(..) => return,
        };
        short_title_into(name, budget, &glyph, title);
        let Some(value) = value.filter(|v| !v.is_empty()) else {
            return;
        };
        let room =
            budget - glyphs_width(name, &glyph, budget) - glyphs_width(" · ", &glyph, budget);
        let end = title.len();
        title.push_str(" · ");
        if let Self::File(_, home) = self {
            let path = crate::home_path::shorten(value, home);
            title.push_str(&crate::elide::cut_path_left(&path, room, glyph).text);
        } else {
            crate::elide::elide_into(value, room, glyph, title);
        }
        if title.len() == end + " · ".len() {
            title.truncate(end);
        }
    }
}

/// A hash of what every tab's width depends on besides its text: the
/// font, the pixel density and the room the repo marker reserves. What the
/// installed fonts have is not in it: [`TabBarCache::prepare`] looks at the
/// font atlas for that.
fn font_hash(
    font: &FontId,
    pixels_per_point: f32,
    marker: RepoMarker,
    wrap: Option<(f32, f32, usize)>,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    font.size.to_bits().hash(&mut h);
    font.family.hash(&mut h);
    pixels_per_point.to_bits().hash(&mut h);
    dot_w(marker).to_bits().hash(&mut h);
    wrap.map(|(w, lead, rows)| (w.to_bits(), lead.to_bits(), rows))
        .hash(&mut h);
    h.finish()
}

/// The font every title is measured in: the medium UI weight at the `Button` size.
/// Measuring in the widest weight keeps a tab's width the same whether it is
/// selected (drawn medium) or not.
pub(super) fn measure_font(style: &egui::Style) -> FontId {
    chrome::medium(TextStyle::Button.resolve(style).size)
}

/// A tab's width, gap included, for a title (and branch label) `text_w`
/// wide, its repo shown by `marker`. Every tab reserves room for the status
/// slot, the close button and, in dot mode, the repo dot, whether a status
/// or a repo shows or not, so none appearing, and no change of state,
/// alters a tab's width: a wrapped row never gains or loses a tab, which
/// would resize every terminal.
pub(super) fn tab_width(text_w: f32, marker: RepoMarker) -> f32 {
    text_w + fixed_w(marker) + GAP
}

/// The room `marker` reserves after the title: the dot's in dot mode; the
/// underline runs along the bottom edge and takes none.
const fn dot_w(marker: RepoMarker) -> f32 {
    match marker {
        RepoMarker::Underline => 0.0,
        // Dot, and any marker added later until it is drawn.
        _ => DOT_W,
    }
}

fn text_width(ui: &Ui, text: &str, font: &FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
        .size()
        .x
}

/// The width of `c` in `font`. A character no font has is measured as
/// drawn (egui draws a box for it; its glyph width reads 0): only then is a
/// text laid out (for a tab, only when the titles change).
pub(crate) fn char_width(ui: &Ui, c: char, font: &FontId) -> f32 {
    let w = ui.ctx().fonts_mut(|f| f.glyph_width(font, c));
    if w > 0.0 || crate::elide::zero_width(c) {
        w
    } else {
        text_width(ui, c.encode_utf8(&mut [0; 4]), font)
    }
}

/// What a tab with an empty title shows.
const EMPTY_TITLE: &str = "Terminal";

/// The title cut to `room` points, each character `glyph` wide
/// ([`crate::elide::elide_into`]); an empty title shows as "Terminal", cut
/// the same way. Written into `out`, which keeps its capacity.
pub(super) fn short_title_into(
    title: &str,
    room: f32,
    glyph: impl Fn(char) -> f32,
    out: &mut String,
) {
    out.clear();
    let shown = if title.is_empty() { EMPTY_TITLE } else { title };
    crate::elide::elide_into(shown, room, glyph, out);
}

/// Splits tabs of the given widths into rows for a bar `available` wide
/// whose bottom row is `last` wide, the first `first_inset` points of row
/// one taken by a lead (the workspace picker and its gap; 0 for none):
/// `order` gets the tab indices, `rows` the ranges of `order` that make
/// each row. Both are cleared first and keep their capacity.
///
/// `Wrap` fills rows greedily, left to right, row one from after the lead;
/// a tab wider than the bar gets a row of its own, and a first tab wider
/// than row one's room leaves row one empty, to the lead. If the bottom row
/// is then wider than `last` (Wrap style's new-tab buttons sit at its end),
/// its last tab moves to a row of its own (a lone tab on row one too, which
/// leaves row one to the lead). `Scroll` keeps every tab on one row (the
/// bar scrolls; the lead is outside it, and `first_inset` is not read). No
/// tabs gives no rows. [`crate::tab_drag::flow`] lays out the same rows.
pub fn tab_rows_into(
    widths: &[f32],
    available: f32,
    last: f32,
    first_inset: f32,
    style: TabStyle,
    order: &mut Vec<usize>,
    rows: &mut Vec<std::ops::Range<usize>>,
) {
    order.clear();
    rows.clear();
    if widths.is_empty() {
        return;
    }
    order.extend(0..widths.len());
    if style == TabStyle::Scroll {
        rows.push(0..widths.len());
        return;
    }
    let inset = first_inset.max(0.0);
    let mut start = 0;
    // The room taken on the current row: the lead's on row one.
    let mut used = inset;
    for (i, &w) in widths.iter().enumerate() {
        // A row holding nothing yet takes any tab; row one holds the lead.
        if (i > start || used > 0.0) && used + w > available {
            rows.push(start..i);
            start = i;
            used = 0.0;
        }
        used += w;
    }
    let end = widths.len();
    // The bottom row is row one, after the lead.
    let led = rows.is_empty() && inset > 0.0;
    if (end - start > 1 || led) && used > last {
        rows.push(start..end - 1);
        start = end - 1;
    }
    rows.push(start..end);
}

mod wrap;
