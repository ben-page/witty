//! The tab bar's tests: layout, painting and clicks. `tooltips` holds the
//! tab tooltips' tests. `scroll` covers navigation and `wrap` row sizing.

use super::cache::{
    Fit, TITLE_FLOOR, fixed_w, measure_font, short_title_into, split_room, tab_width,
};
use super::tab::{click_command, close_rect, repo_marker_area, status_slot, title_font};
use super::*;
use crate::chrome;
use crate::new_button::PINNED_W;
use crate::test_events::{button, primary};
use crate::test_frame::HeadlessUi;
use egui::{Color32, FontId, pos2};
use witty_config::{RepoMarker, Rgb, TAB_MAX_WIDTH_DEFAULT, TAB_MAX_WIDTH_MIN};
use witty_protocol::{BranchView, StatusView};

mod scroll;
mod tooltips;
mod wrap;

#[test]
fn tab_width_counts_the_close_button_and_the_dot() {
    let dot = tab_width(50.0, RepoMarker::Dot);
    let line = tab_width(50.0, RepoMarker::Underline);
    assert_eq!(dot - line, DOT_W, "only the dot's width tells them apart");
    assert_eq!(
        line,
        50.0 + PAD + MARK_W + MARK_GAP + CLOSE_GAP + CLOSE_S + CLOSE_INSET + GAP,
        "the status slot and the close button on every tab"
    );
}

#[test]
fn titles_are_measured_in_the_active_tabs_font() {
    let mut style = egui::Style::default();
    chrome::apply_style_to(
        &mut style,
        &chrome::chrome_colors(&witty_config::ColorScheme::default()),
    );
    let f = measure_font(&style);
    assert_eq!(f.family, egui::FontFamily::Name(chrome::MEDIUM.into()));
    assert_eq!(f.size, TextStyle::Button.resolve(&style).size);
}

#[test]
fn the_close_button_has_the_titles_font() {
    let regular = FontId::proportional(13.5);
    assert_eq!(title_font(false, &regular), regular);
    let active = title_font(true, &regular);
    assert_eq!(active, chrome::medium(13.5));
    assert_ne!(active, regular);
}

#[test]
fn the_status_slot_is_left_and_the_close_button_right() {
    let tab = Rect::from_min_size(pos2(10.0, 0.0), vec2(120.0, TAB_H));
    let status = status_slot(tab);
    assert!(tab.contains_rect(status));
    assert_eq!(status.left(), tab.left() + PAD);
    assert_eq!(status.center().y, tab.center().y);
    let close = close_rect(tab);
    assert!(tab.contains_rect(close));
    assert_eq!(close.size(), vec2(22.0, 22.0));
    assert_eq!(close.right(), tab.right() - CLOSE_INSET);
    assert_eq!(close.center().y, tab.center().y);
    let dot = repo_marker_area(tab, RepoMarker::Dot);
    assert!(dot.right() <= close.left() && dot.left() > status.right());
    let line = repo_marker_area(tab, RepoMarker::Underline);
    assert_eq!(line.bottom(), tab.bottom());
    assert!(line.left() > tab.left() && line.right() < tab.right());
}

#[test]
fn a_click_on_the_visible_close_button_closes_elsewhere_selects() {
    let tab = Rect::from_min_size(pos2(10.0, 0.0), vec2(120.0, TAB_H));
    let close = close_rect(tab);
    let id = TabId::from(2);
    assert_eq!(
        click_command(id, tab, tab, Some(close.center())),
        Command::CloseTab(id)
    );
    assert_eq!(
        click_command(id, tab, tab, Some(pos2(tab.left() + 5.0, tab.center().y))),
        Command::SelectTab(id)
    );
    assert_eq!(click_command(id, tab, tab, None), Command::SelectTab(id));
    // The tab's right part, half the close button, is out of view: a
    // point there is not on the button.
    let visible = Rect::from_x_y_ranges(tab.left()..=close.center().x, tab.y_range());
    let covered = close.center() + vec2(close.width() / 4.0, 0.0);
    assert_eq!(
        click_command(id, tab, visible, Some(covered)),
        Command::SelectTab(id)
    );
    let shown = close.center() - vec2(close.width() / 4.0, 0.0);
    assert_eq!(
        click_command(id, tab, visible, Some(shown)),
        Command::CloseTab(id)
    );
}

/// A bar drawn in real frames (Inter installed) in a window (720 × 400
/// unless set), with what the tests look at.
struct Bar {
    /// The frames' context and the window's size, in points.
    ui: HeadlessUi,
    cache: TabBarCache,
    style: TabStyle,
    /// How the tabs show their repo (a dot unless set).
    repo_marker: RepoMarker,
    decos: Vec<TabDeco>,
    /// The terminals the tabs' layouts name (none unless set).
    terminals: HashMap<TerminalId, TerminalView>,
    git: HashMap<TabId, GitDetails>,
    /// The longest tab, in points (the default unless set).
    max_width: f32,
    show_agent_icons: bool,
    /// Whether the wheel switches tabs (on unless set).
    wheel_switches: bool,
    /// The active tab of every [`Bar::step`] frame.
    active: usize,
    /// Where each tab was drawn in the last frame, in index order.
    rects: Vec<Rect>,
    /// The shapes of the last frame.
    shapes: Vec<egui::epaint::ClippedShape>,
    /// The chrome's colours the bar is drawn in.
    colors: ChromeColors,
    /// The widgets the last frame named for assistive technology, and
    /// where they were.
    labels: Vec<(String, Rect)>,
    /// egui's clock at the last frame, in seconds.
    time: f64,
    /// The height the bar took in the last frame.
    height: f32,
    /// The id of the last `Sync` the window would have sent after a pick.
    syncs: u64,
    /// The width of the lead drawn before row one's first tab (none
    /// unless set).
    lead: Option<f32>,
    /// Where the last frame drew the lead.
    lead_rect: Rect,
}

/// One frame of a [`Bar`]: the tab list it draws, the active tab,
/// egui's clock and the input events.
struct BarFrame<'a> {
    tabs: &'a [TabView],
    active: usize,
    time: f64,
    events: Vec<egui::Event>,
}

/// The time between two [`Bar::step`] frames.
const STEP: f64 = 1.0 / 60.0;

impl Bar {
    fn new(style: TabStyle, decos: &[TabDeco]) -> Self {
        let ui = HeadlessUi::unstyled(vec2(720.0, 400.0));
        ui.ctx.enable_accesskit();
        Self {
            ui,
            cache: TabBarCache::default(),
            style,
            repo_marker: RepoMarker::Dot,
            decos: decos.to_vec(),
            terminals: HashMap::new(),
            git: HashMap::new(),
            max_width: TAB_MAX_WIDTH_DEFAULT,
            show_agent_icons: true,
            wheel_switches: true,
            active: 0,
            rects: Vec::new(),
            shapes: Vec::new(),
            colors: chrome::chrome_colors(&witty_config::ColorScheme::default()),
            labels: Vec::new(),
            time: 0.0,
            height: 0.0,
            syncs: 0,
            lead: None,
            lead_rect: Rect::NOTHING,
        }
    }

    /// Runs `tab_bar` for one frame; returns what it picked.
    fn frame(&mut self, f: BarFrame<'_>) -> Option<Command> {
        let colors = self.colors;
        let terminals = &self.terminals;
        let shortcuts = NewShortcuts::default();
        // A window showing these tabs, no pane focused; a tab's menu aims
        // it at that tab and its focused terminal.
        let facts = WindowFacts {
            tabs: f.tabs,
            active_tab: f.tabs.get(f.active).map(|t| t.id),
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let tab_facts = |tab: TabId| WindowFacts {
            active_tab: Some(tab),
            focused: f
                .tabs
                .iter()
                .find(|t| t.id == tab)
                .and_then(witty_protocol::TabView::focused),
            ..facts
        };
        let mut picked = None;
        let mut height = 0.0;
        let max_height = self.ui.screen.y / 3.0;
        let (max_width, wheel_switches) = (self.max_width, self.wheel_switches);
        let lead_width = self.lead;
        let mut lead_rect = Rect::NOTHING;
        let (decos, style, repo_marker, cache, rects) = (
            &self.decos,
            self.style,
            self.repo_marker,
            &mut self.cache,
            &mut self.rects,
        );
        let drawn = self.ui.frame_at(f.time, f.events, |ui| {
            let model = TabBarModel {
                tabs: f.tabs,
                workspace: "dev",
                git: &self.git,
                browser_path: &|_| None,
                decos,
                active: f.active,
                style,
                repo_marker,
                max_height,
                max_width,
                show_agent_icons: self.show_agent_icons,
                wheel_switches,
                profiles: &[],
                shortcuts: &shortcuts,
                facts,
                tab_facts: &tab_facts,
                terminals,
                colors: &colors,
            };
            let mut draw = |ui: &mut Ui, rect: Rect| {
                ui.painter().rect_filled(rect, 4.0, colors.picker);
                lead_rect = rect;
            };
            let lead = lead_width.map(|width| BarLead {
                width,
                draw: &mut draw,
            });
            picked = tab_bar(ui, &model, cache, rects, lead).picked;
            height = ui.min_rect().height();
        });
        self.height = height;
        self.lead_rect = lead_rect;
        self.shapes = drawn.shapes;
        self.labels = drawn.labels;
        self.time = f.time;
        // The window sends a pick of a tab it has, with a `Sync` after it,
        // and records it (no `Synced` comes back here).
        if let Some(Command::SelectTab(tab)) = picked
            && tab_index(f.tabs, tab).is_some()
        {
            self.syncs += 1;
            self.cache.select_tab_sent(tab, self.syncs);
        }
        picked
    }

    /// Runs a frame [`STEP`] after the last one, with tab
    /// [`Bar::active`] active (tab 0 unless set).
    fn step(&mut self, tabs: &[TabView], events: Vec<egui::Event>) -> Option<Command> {
        let time = self.time + STEP;
        self.frame(BarFrame {
            tabs,
            active: self.active,
            time,
            events,
        })
    }

    /// The rect of the text `text` the last frame drew, anywhere.
    fn text_rect(&self, text: &str) -> Option<Rect> {
        self.shapes.iter().find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(Rect::from_min_size(t.pos, t.galley.size()))
            }
            _ => None,
        })
    }

    /// Every rect of the text `text` the last frame drew, in paint order
    /// (the bar's layer before the floating copy's).
    fn text_rects(&self, text: &str) -> Vec<Rect> {
        self.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .collect()
    }

    /// The rect of the widget the last frame named `label` for assistive
    /// technology.
    fn labeled(&self, label: &str) -> Option<Rect> {
        self.labels
            .iter()
            .find_map(|(l, r)| (l == label).then_some(*r))
    }

    /// The bounds of the dashes the last frame drew in the open slot's
    /// colour: the slot, if one is open.
    fn slot(&self) -> Option<Rect> {
        let mut bounds = Rect::NOTHING;
        for cs in &self.shapes {
            if let egui::Shape::LineSegment { points, stroke } = &cs.shape
                && stroke.color == drag::shapes::slot_color(&self.colors)
            {
                bounds = bounds.union(Rect::from_two_pos(points[0], points[1]));
            }
        }
        bounds.is_positive().then_some(bounds)
    }

    /// The rects the last frame outlined in the selection colour.
    fn selection_outlines(&self) -> Vec<Rect> {
        let color = self.ui.ctx.global_style().visuals.selection.stroke.color;
        self.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 && r.stroke.color == color => {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect()
    }

    fn rows(&self) -> Vec<Vec<usize>> {
        self.cache
            .rows
            .iter()
            .map(|r| self.cache.order[r.clone()].to_vec())
            .collect()
    }

    /// The rect of the text `text` the last frame drew inside `tab`.
    fn text_in(&self, tab: Rect, text: &str) -> Rect {
        self.shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == text && tab.contains(t.pos) => {
                    Some(Rect::from_min_size(t.pos, t.galley.size()))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {text:?} drawn in {tab:?}"))
    }

    /// The width of `text` in `font`, measured as the bar measures.
    fn width(&self, text: &str, font: FontId) -> f32 {
        self.ui.ctx.fonts_mut(|f| {
            f.layout_no_wrap(text.to_owned(), font, Color32::WHITE)
                .size()
                .x
        })
    }
}

const TITLES: [&str; 10] = [
    "zsh",
    "vim",
    "cargo watch",
    "ssh prod",
    "htop",
    "a",
    "bb",
    "ccc",
    "dddd",
    "eeeee",
];

/// Runs `tab_bar` in a real frame (Inter installed) for the ten
/// `TITLES` in a bar 600 wide, in a window tall enough that every row is
/// in view (a third of it is more than ten rows).
fn draw_bar(active: usize, status: Option<StatusView>, decos: &[TabDeco]) -> Bar {
    let mut all = tabs(&TITLES);
    if let Some(s) = status {
        all[3].status = s;
    }
    let mut bar = Bar::new(TabStyle::Wrap, decos);
    bar.ui.screen = vec2(600.0, 1600.0);
    for _ in 0..2 {
        // The first frame installs the fonts.
        bar.frame(BarFrame {
            tabs: &all,
            active,
            time: 0.0,
            events: Vec::new(),
        });
    }
    bar
}

/// Five tabs, ids 0 to 4. Tabs 3 and 4 share a title: the tab that
/// slides into position 3 looks like the one that left it.
fn five_tabs() -> Vec<TabView> {
    tabs(&["zsh", "vim", "htop", "zsh", "zsh"])
}

/// A bar of `list`, after the frames that install the fonts.
fn bar_of(list: &[TabView]) -> Bar {
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.step(list, Vec::new());
    bar.step(list, Vec::new());
    bar
}

/// Presses on tab `from` of `list` and drags it onto `onto` (a point);
/// returns what each frame picked.
fn start_drag(
    bar: &mut Bar,
    list: &[TabView],
    from: usize,
    onto: egui::Pos2,
) -> Vec<Option<Command>> {
    let at = bar.rects[from].center();
    let picked = vec![
        bar.step(list, vec![egui::Event::PointerMoved(at)]),
        bar.step(list, vec![primary(at, true)]),
        bar.step(list, vec![egui::Event::PointerMoved(at + vec2(10.0, 0.0))]),
        bar.step(list, vec![egui::Event::PointerMoved(onto)]),
        bar.step(list, Vec::new()),
    ];
    assert_eq!(
        dragged(bar),
        Some(list[from].id),
        "the drag of tab {from} started"
    );
    picked
}

/// The tab the drag-and-drop payload names, if a tab is being dragged.
fn dragged(bar: &Bar) -> Option<TabId> {
    egui::DragAndDrop::payload::<TabDrag>(&bar.ui.ctx).map(|d| d.tab)
}

/// Clicks the primary button at `at`, after moving there; returns what
/// each frame picked.
fn click(bar: &mut Bar, list: &[TabView], at: egui::Pos2) -> Vec<Option<Command>> {
    vec![
        bar.step(list, vec![egui::Event::PointerMoved(at)]),
        bar.step(list, vec![primary(at, true)]),
        bar.step(list, vec![primary(at, false)]),
    ]
}

/// Releases the primary button at `at`, after moving there, over two
/// frames of `list`; returns what each frame picked.
fn release(bar: &mut Bar, list: &[TabView], at: egui::Pos2) -> Vec<Option<Command>> {
    vec![
        bar.step(list, vec![egui::Event::PointerMoved(at)]),
        bar.step(list, vec![primary(at, false)]),
    ]
}

/// The commands among `picked`.
fn commands(picked: Vec<Option<Command>>) -> Vec<Command> {
    picked.into_iter().flatten().collect()
}

/// A point on the left half of `tab`, a quarter of its width in.
fn front(tab: Rect) -> egui::Pos2 {
    tab.left_center() + vec2(tab.width() / 4.0, 0.0)
}

/// A point on the right half of `tab`, a quarter of its width in.
fn back(tab: Rect) -> egui::Pos2 {
    tab.right_center() - vec2(tab.width() / 4.0, 0.0)
}

/// Drags tab `from` of `list` and drops it at `at`; returns the
/// commands given.
fn drop_at(bar: &mut Bar, list: &[TabView], from: usize, at: egui::Pos2) -> Vec<Command> {
    let mut picked = start_drag(bar, list, from, at);
    picked.extend(release(bar, list, at));
    commands(picked)
}

#[test]
fn a_drop_moves_the_dragged_tab_after_an_earlier_tab_closes() {
    let all = five_tabs();
    let mut bar = bar_of(&all);
    let first = front(bar.rects[0]);
    let mut picked = start_drag(&mut bar, &all, 3, first);
    // Tab 1's shell exits before the release: the dragged tab (id 3)
    // is now at index 2, and the other "zsh" (id 4) at index 3.
    let mut closed = all.clone();
    closed.remove(1);
    picked.push(bar.step(&closed, Vec::new()));
    picked.extend(release(&mut bar, &closed, first));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(3),
            to: 0
        }]
    );
}

#[test]
fn a_drop_moves_the_dragged_tab_after_a_tab_is_inserted_before_it() {
    let all = five_tabs();
    let mut bar = bar_of(&all);
    let first = front(bar.rects[0]);
    let mut picked = start_drag(&mut bar, &all, 3, first);
    // Promote Pane to Tab inserts a "zsh" tab (id 9) first: the dragged
    // tab is now at index 4, and the drop lands on the new tab.
    let mut inserted = all.clone();
    inserted.insert(0, tabs(&["zsh"]).remove(0));
    inserted[0].id = TabId::from(9);
    picked.push(bar.step(&inserted, Vec::new()));
    let onto = front(bar.rects[0]);
    picked.extend(release(&mut bar, &inserted, onto));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(3),
            to: 0
        }]
    );
}

#[test]
fn a_drag_whose_tab_is_gone_drops_nothing() {
    let all = five_tabs();
    let mut bar = bar_of(&all);
    let first = bar.rects[0].center();
    let mut picked = start_drag(&mut bar, &all, 3, first);
    // The dragged tab's own shell exits before the release.
    let mut closed = all.clone();
    closed.remove(3);
    picked.push(bar.step(&closed, Vec::new()));
    picked.extend(release(&mut bar, &closed, first));
    assert_eq!(commands(picked), Vec::<Command>::new());
}

#[test]
fn a_click_after_a_lost_tab_release_selects() {
    let all = five_tabs();
    // The drag's release never arrives: the window loses focus with the
    // button still down, or the pointer leaves the window.
    let lost: [(&str, Vec<egui::Event>); 2] = [
        ("focus lost", vec![egui::Event::WindowFocused(false)]),
        ("pointer gone", vec![egui::Event::PointerGone]),
    ];
    for (how, events) in lost {
        let mut bar = bar_of(&all);
        let first = bar.rects[0].center();
        let mut picked = start_drag(&mut bar, &all, 3, first);
        picked.push(bar.step(&all, events));
        picked.push(bar.step(&all, Vec::new()));
        // Leaving the window with the button down may be a drag out to
        // another window: the drag is kept until the next press.
        assert_eq!(dragged(&bar), Some(TabId::from(3)), "{how}: drag kept");
        picked.push(bar.step(&all, vec![egui::Event::WindowFocused(true)]));
        assert_eq!(commands(picked), Vec::<Command>::new(), "{how}: no drop");
        let second = bar.rects[1].center();
        let picked = click(&mut bar, &all, second);
        assert_eq!(
            commands(picked),
            vec![Command::SelectTab(TabId::from(1))],
            "{how}: the click selects"
        );
        assert_eq!(dragged(&bar), None, "{how}: no drag is left");
    }
    // After a lost release, a click whose press and release arrive in one
    // frame still selects.
    let mut bar = bar_of(&all);
    let first = bar.rects[0].center();
    let mut picked = start_drag(&mut bar, &all, 3, first);
    picked.push(bar.step(&all, vec![egui::Event::WindowFocused(false)]));
    picked.push(bar.step(&all, vec![egui::Event::WindowFocused(true)]));
    let second = bar.rects[1].center();
    picked.push(bar.step(&all, vec![egui::Event::PointerMoved(second)]));
    picked.push(bar.step(&all, vec![primary(second, true), primary(second, false)]));
    assert_eq!(
        commands(picked),
        vec![Command::SelectTab(TabId::from(1))],
        "one frame"
    );
    assert_eq!(dragged(&bar), None, "one frame: no drag is left");
    // A release that does arrive, with the next press in the same frame,
    // is still a drop.
    let mut bar = bar_of(&all);
    let at = front(bar.rects[0]);
    let mut picked = start_drag(&mut bar, &all, 3, at);
    picked.push(bar.step(&all, vec![primary(at, false), primary(at, true)]));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(3),
            to: 0
        }]
    );
}

#[test]
fn a_same_window_drop_lands_by_the_half_hit() {
    // The server's MoveTab removes the tab at `from`, then inserts it at
    // `to`: the gap a drop hits counts one less past the dragged tab.
    let all = five_tabs();
    let mut bar = bar_of(&all);
    assert_eq!(bar.rows().len(), 1, "five tabs fit one row");
    let r = bar.rects.clone();
    let mv = |tab: u64, to| {
        vec![Command::MoveTab {
            tab: TabId::from(tab),
            to,
        }]
    };
    let none = Vec::<Command>::new();
    // Before or after a tab by the half hit.
    assert_eq!(drop_at(&mut bar, &all, 3, back(r[0])), mv(3, 1));
    assert_eq!(drop_at(&mut bar, &all, 3, front(r[0])), mv(3, 0));
    assert_eq!(drop_at(&mut bar, &all, 1, front(r[3])), mv(1, 2));
    assert_eq!(drop_at(&mut bar, &all, 1, back(r[3])), mv(1, 3));
    // On the dragged tab itself, either half: no move.
    assert_eq!(drop_at(&mut bar, &all, 2, front(r[2])), none, "own front");
    assert_eq!(drop_at(&mut bar, &all, 2, back(r[2])), none, "own back");
    // On a neighbour's near half: the gap beside the dragged tab.
    assert_eq!(drop_at(&mut bar, &all, 2, back(r[1])), none, "left near");
    assert_eq!(drop_at(&mut bar, &all, 2, front(r[3])), none, "right near");
    // The bar's empty space, past the last tab: to the end.
    let past = pos2(r[4].right() + 150.0, r[4].center().y);
    assert_eq!(drop_at(&mut bar, &all, 1, past), mv(1, 4), "past the end");
    assert_eq!(drop_at(&mut bar, &all, 4, past), none, "already last");
    // Off the bar, the release is the app's (a drag out, or a cancel):
    // beside the window at a row's height, and over the panes.
    let beside = pos2(-5.0, r[0].center().y);
    assert_eq!(drop_at(&mut bar, &all, 3, beside), none, "outside");
    let below = pos2(r[0].center().x, 300.0);
    assert_eq!(drop_at(&mut bar, &all, 3, below), none, "over the panes");

    // Wrapped rows (Wrap style): the ten titles take more than one row.
    let ten = tabs(&TITLES);
    let mut bar = bar_of(&ten);
    let rows = bar.rows();
    assert!(
        rows.len() > 1,
        "the bar must wrap for this to mean anything"
    );
    let r = bar.rects.clone();
    let (end0, start1) = (rows[0][rows[0].len() - 1], rows[1][0]);
    assert_eq!(start1, end0 + 1);
    // The second row's first tab, front half: before it.
    assert_eq!(
        drop_at(&mut bar, &ten, 0, front(r[start1])),
        mv(0, start1 - 1)
    );
    assert_eq!(drop_at(&mut bar, &ten, 9, front(r[start1])), mv(9, start1));
    // The first row's last tab, back half: the same gap.
    assert_eq!(drop_at(&mut bar, &ten, 0, back(r[end0])), mv(0, end0));
    // Between the rows, just above the second: on it, by the half hit.
    let (above, below) = (r[end0].bottom(), r[start1].top());
    assert!(
        above < below,
        "the rows must have a gap for this to mean anything"
    );
    let between = pos2(front(r[start1]).x, below - 1.0);
    assert_eq!(
        drop_at(&mut bar, &ten, 0, between),
        mv(0, start1 - 1),
        "between rows"
    );
}

/// Whether `a` and `b` are the same rect within a point.
fn near(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() < 1.0 && (a.max - b.max).length() < 1.0
}

/// Where the last frame drew the titles of `list` ("tab N" titles), each
/// drawn exactly once.
fn titles_drawn(bar: &Bar, list: &[TabView]) -> Vec<Rect> {
    list.iter()
        .map(|t| {
            let mut drawn = bar.text_rects(&t.title);
            // A tooltip below the strip can repeat the title after a drop.
            drawn.retain(|rect| rect.center().y < bar.height);
            assert_eq!(drawn.len(), 1, "{} is drawn once: {drawn:?}", t.title);
            drawn[0]
        })
        .collect()
}

/// Asserts the last frame drew tab `i`'s title at `at` (its title rect at
/// rest, `rest`, moved by `by`).
fn assert_moved(bar: &Bar, list: &[TabView], i: usize, rest: Rect, by: egui::Vec2) {
    let drawn = bar.text_rects(&list[i].title);
    assert!(
        drawn
            .first()
            .is_some_and(|d| (d.min - (rest.min + by)).length() < 0.5),
        "tab {i} drawn at {drawn:?}, expected {:?}",
        rest.min + by
    );
}

#[test]
fn a_dragged_tab_opens_a_slot_at_the_gap_it_would_drop_in() {
    let all = numbered(5);
    // Leftward: tab 3 over tab 1's front half, the gap before tab 1.
    let mut bar = bar_of(&all);
    assert_eq!(bar.rows().len(), 1, "five tabs fit one row");
    let r = bar.rects.clone();
    let rest = titles_drawn(&bar, &all);
    let at = front(r[1]);
    let mut picked = start_drag(&mut bar, &all, 3, at);
    let width = r[3].width();
    let open = Rect::from_min_size(r[1].min, vec2(width, TAB_H));
    let slot = bar.slot().expect("a slot is open");
    assert!(near(slot, open), "slot {slot:?}, expected {open:?}");
    assert_eq!(bar.selection_outlines(), Vec::<Rect>::new(), "no outline");
    let by = vec2(width + GAP, 0.0);
    for (i, shift) in [
        (0, egui::Vec2::ZERO),
        (1, by),
        (2, by),
        (4, egui::Vec2::ZERO),
    ] {
        assert_moved(&bar, &all, i, rest[i], shift);
    }
    // The dragged tab leaves the bar and follows the pointer, held where
    // it was pressed.
    let grab = at - r[3].center();
    let drawn = bar.text_rects(&all[3].title);
    assert_eq!(drawn.len(), 1, "tab 3 is drawn only floating: {drawn:?}");
    assert!(
        (drawn[0].min - (rest[3].min + grab)).length() < 0.5,
        "the floating tab 3 at {drawn:?}"
    );
    picked.extend(release(&mut bar, &all, at));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(3),
            to: 1
        }]
    );

    // Rightward: tab 1 over tab 3's back half, the gap after tab 3. The
    // tabs between close up; the slot opens where they end.
    let mut bar = bar_of(&all);
    let at = back(r[3]);
    let mut picked = start_drag(&mut bar, &all, 1, at);
    let width = r[1].width();
    let open = Rect::from_min_size(
        pos2(r[4].left() - width - GAP, r[4].top()),
        vec2(width, TAB_H),
    );
    let slot = bar.slot().expect("a slot is open");
    assert!(near(slot, open), "slot {slot:?}, expected {open:?}");
    assert_eq!(bar.selection_outlines(), Vec::<Rect>::new(), "no outline");
    let by = vec2(-(width + GAP), 0.0);
    for (i, shift) in [
        (0, egui::Vec2::ZERO),
        (2, by),
        (3, by),
        (4, egui::Vec2::ZERO),
    ] {
        assert_moved(&bar, &all, i, rest[i], shift);
    }
    picked.extend(release(&mut bar, &all, at));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(1),
            to: 3
        }]
    );
}

#[test]
fn over_its_own_gap_the_slot_sits_in_the_tabs_place() {
    let all = numbered(5);
    let bar = bar_of(&all);
    let r = bar.rects.clone();
    let rest = titles_drawn(&bar, &all);
    for (name, at) in [
        ("own front", front(r[2])),
        ("own back", back(r[2])),
        ("left near", back(r[1])),
        ("right near", front(r[3])),
    ] {
        let mut bar = bar_of(&all);
        let mut picked = start_drag(&mut bar, &all, 2, at);
        let slot = bar
            .slot()
            .unwrap_or_else(|| panic!("{name}: a slot is open"));
        assert!(
            near(slot, r[2]),
            "{name}: slot {slot:?}, tab 2 at {:?}",
            r[2]
        );
        assert_eq!(
            bar.selection_outlines(),
            Vec::<Rect>::new(),
            "{name}: no outline"
        );
        for i in [0, 1, 3, 4] {
            assert_moved(&bar, &all, i, rest[i], egui::Vec2::ZERO);
        }
        picked.extend(release(&mut bar, &all, at));
        assert_eq!(commands(picked), Vec::<Command>::new(), "{name}: no move");
    }
}

#[test]
fn off_the_bar_the_slot_closes() {
    let all = numbered(5);
    let mut bar = bar_of(&all);
    let r = bar.rects.clone();
    let rest = titles_drawn(&bar, &all);
    let mut picked = start_drag(&mut bar, &all, 1, front(r[3]));
    assert!(bar.slot().is_some(), "a slot is open over the bar");
    for (name, at) in [
        ("over the panes", pos2(r[3].center().x, 300.0)),
        ("beside the window", pos2(-5.0, r[0].center().y)),
    ] {
        picked.push(bar.step(&all, vec![egui::Event::PointerMoved(at)]));
        assert_eq!(bar.slot(), None, "{name}: no slot");
        assert_eq!(titles_drawn(&bar, &all), rest, "{name}: tabs in place");
        assert_eq!(dragged(&bar), Some(all[1].id), "{name}: still dragging");
    }
    assert_eq!(commands(picked), Vec::<Command>::new());
}

#[test]
fn over_the_empty_space_the_slot_opens_at_the_end_and_the_space_is_outlined() {
    let all = numbered(5);
    for style in [TabStyle::Wrap, TabStyle::Scroll] {
        let mut bar = Bar::new(style, &[]);
        bar.step(&all, Vec::new());
        bar.step(&all, Vec::new());
        let r = bar.rects.clone();
        // Right of the last tab, or of "+ New ▾" in Scroll style.
        let x = if style == TabStyle::Scroll {
            bar.text_rect("▾").expect("\"▾\" is drawn").right() + 20.0
        } else {
            r[4].right() + 30.0
        };
        let at = pos2(x, r[4].center().y);
        let mut picked = start_drag(&mut bar, &all, 1, at);
        let width = r[1].width();
        let end = Rect::from_min_max(pos2(r[4].right() - width, r[4].top()), r[4].max);
        let slot = bar
            .slot()
            .unwrap_or_else(|| panic!("{style:?}: a slot is open"));
        assert!(
            near(slot, end),
            "{style:?}: slot {slot:?}, expected {end:?}"
        );
        let outlines = bar.selection_outlines();
        assert_eq!(outlines.len(), 1, "{style:?}: one outline: {outlines:?}");
        let space = outlines[0];
        assert!(space.contains(at), "{style:?}: {space:?} holds the pointer");
        assert!(
            space.left() >= slot.right(),
            "{style:?}: {space:?} after the slot"
        );
        assert!(
            space.right() <= bar.ui.screen.x,
            "{style:?}: {space:?} in the window"
        );
        assert_eq!(
            space.y_range(),
            r[4].y_range(),
            "{style:?}: the row's height"
        );
        if style == TabStyle::Scroll {
            let arrow = bar.text_rect("▾").expect("\"▾\" is drawn");
            assert!(space.left() >= arrow.right(), "{style:?}: after \"▾\"");
        } else {
            let plus = bar.labeled("New Tab").expect("the pinned + is drawn");
            assert!(space.right() <= plus.left(), "{style:?}: before the +");
        }
        picked.extend(release(&mut bar, &all, at));
        assert_eq!(
            commands(picked),
            vec![Command::MoveTab {
                tab: TabId::from(1),
                to: 4
            }],
            "{style:?}"
        );
    }
}

#[test]
fn wrapped_rows_reflow_around_the_slot() {
    let all = numbered(10);
    let mut bar = bar_of(&all);
    let rows = bar.rows();
    assert!(
        rows.len() > 1,
        "the bar must wrap for this to mean anything"
    );
    let r = bar.rects.clone();
    let rest = titles_drawn(&bar, &all);
    let (last0, first1) = (rows[0][rows[0].len() - 1], rows[1][0]);
    // Row 1's first tab over row 0's first tab: row 0 would not hold it,
    // so the slot pushes row 0's last tab to the start of row 1.
    let at = front(r[0]);
    let mut picked = start_drag(&mut bar, &all, first1, at);
    let open = Rect::from_min_size(r[0].min, vec2(r[first1].width(), TAB_H));
    let slot = bar.slot().expect("a slot is open");
    assert!(near(slot, open), "slot {slot:?}, expected {open:?}");
    assert_moved(&bar, &all, last0, rest[last0], r[first1].min - r[last0].min);
    picked.extend(release(&mut bar, &all, at));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: all[first1].id,
            to: 0
        }]
    );
}

#[test]
fn between_wrapped_rows_the_slot_stays_on_a_row() {
    let ten = numbered(10);
    let mut bar = bar_of(&ten);
    let rows = bar.rows();
    assert!(
        rows.len() > 1,
        "the bar must wrap for this to mean anything"
    );
    let r = bar.rects.clone();
    let (end0, start1) = (rows[0][rows[0].len() - 1], rows[1][0]);
    let (above, below) = (r[end0].bottom(), r[start1].top());
    assert!(
        above < below,
        "the rows must have a gap for this to mean anything"
    );
    // Tab 0 dragged down across the space between the rows, over row 1's
    // third tab.
    let at = pos2(r[start1 + 2].center().x, f32::midpoint(above, below));
    let mut picked = start_drag(&mut bar, &ten, 0, at);
    let slot = bar.slot().expect("a slot is open");
    let w0 = r[0].width();
    let end = Rect::from_min_max(pos2(r[9].right() - w0, r[9].top()), r[9].max);
    assert!(!near(slot, end), "the slot {slot:?} jumped to the end");
    picked.extend(release(&mut bar, &ten, at));
    let moved = commands(picked);
    assert!(
        matches!(
            moved.as_slice(),
            [Command::MoveTab { tab, to }] if *tab == TabId::from(0) && *to < 9
        ),
        "the drop stays on a row: {moved:?}"
    );
}

#[test]
fn tabs_are_painted_under_the_scroll_areas_fade() {
    let all = numbered(40);
    for style in [TabStyle::Scroll, TabStyle::Wrap] {
        let mut bar = Bar::new(style, &[]);
        settle(&mut bar, &all);
        let fade = bar
            .shapes
            .iter()
            .position(|cs| matches!(cs.shape, egui::Shape::Mesh(_)))
            .unwrap_or_else(|| panic!("{style:?}: the scroll area draws a fade"));
        let last_title = bar
            .shapes
            .iter()
            .rposition(|cs| {
                matches!(&cs.shape, egui::Shape::Text(t) if t.galley.text().starts_with("tab "))
            })
            .unwrap_or_else(|| panic!("{style:?}: titles are drawn"));
        assert!(
            last_title < fade,
            "{style:?}: a title (shape {last_title}) is painted over the fade (shape {fade})"
        );
    }
}

#[test]
fn a_scroll_style_drag_to_the_edge_scrolls_the_slot_into_view() {
    let all = numbered(40);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let new = bar.text_rect("+ New").expect("\"+ New\" is drawn");
    let seen = (0..all.len())
        .filter(|&i| bar.rects[i].is_positive())
        .max()
        .expect("a tab is in view");
    let edge = bar.rects[seen];
    assert!(
        edge.width() < bar.cache.widths[seen] - GAP - 1.0,
        "tab {seen} is cut off by \"+ New\", for this to mean anything"
    );
    let rest = bar.text_rect(&all[1].title).expect("tab 1 is drawn");
    let press = bar.rects[1].center();
    let at = back(edge);
    let mut picked = start_drag(&mut bar, &all, 1, at);
    for _ in 0..10 {
        picked.push(bar.step(&all, Vec::new()));
    }
    let slot = bar.slot().expect("a slot is open");
    assert!(
        slot.left() >= 0.0 && slot.right() <= new.left() + 0.5,
        "the slot {slot:?} is scrolled into view (\"+ New\" at {new:?})"
    );
    let floating = bar.text_rects(&all[1].title);
    assert_eq!(floating.len(), 1, "tab 1 floats: {floating:?}");
    assert!(
        (floating[0].min - (rest.min + (at - press))).length() < 0.5,
        "the floating tab 1 at {floating:?} stays held where it was pressed"
    );
    picked.extend(release(&mut bar, &all, at));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(1),
            to: seen
        }]
    );
}

#[test]
fn a_drop_keeps_its_order_until_the_new_order_arrives() {
    let all = numbered(5);
    let mut bar = bar_of(&all);
    let r = bar.rects.clone();
    let rest = titles_drawn(&bar, &all);
    let at = front(r[1]);
    let drop = |bar: &mut Bar| {
        let mut picked = start_drag(bar, &all, 3, at);
        picked.extend(release(bar, &all, at));
        assert_eq!(
            commands(picked),
            vec![Command::MoveTab {
                tab: TabId::from(3),
                to: 1
            }]
        );
    };
    drop(&mut bar);
    // The release frame and the next, before the new order arrives: tab 3
    // in the slot's place, tabs 1 and 2 after it.
    let by = vec2(r[3].width() + GAP, 0.0);
    for frame in ["release", "next"] {
        if frame == "next" {
            bar.step(&all, Vec::new());
        }
        assert_eq!(bar.slot(), None, "{frame}: no slot outline");
        titles_drawn(&bar, &all);
        assert_moved(&bar, &all, 3, rest[3], r[1].min - r[3].min);
        for (i, shift) in [
            (0, egui::Vec2::ZERO),
            (1, by),
            (2, by),
            (4, egui::Vec2::ZERO),
        ] {
            assert_moved(&bar, &all, i, rest[i], shift);
        }
    }
    // The new order arrives: every tab where it rests.
    let moved: Vec<TabView> = [0, 3, 1, 2, 4].iter().map(|&i| all[i].clone()).collect();
    bar.step(&moved, Vec::new());
    let inset = rest[0].min - r[0].min;
    for (k, t) in titles_drawn(&bar, &moved).iter().enumerate() {
        assert!(
            (t.min - (bar.rects[k].min + inset)).length() < 0.5,
            "{} at {t:?} rests at {:?}",
            moved[k].title,
            bar.rects[k]
        );
    }
    // An order that never arrives: after half a second the bar shows the
    // order it has.
    let mut bar = bar_of(&all);
    drop(&mut bar);
    for _ in 0..40 {
        bar.step(&all, Vec::new());
    }
    assert_eq!(titles_drawn(&bar, &all), rest, "back to the list's order");
}

/// Right-clicks tab `index` of `list` and draws its menu; returns what
/// each frame picked.
fn open_menu(bar: &mut Bar, list: &[TabView], index: usize) -> Vec<Option<Command>> {
    let at = bar.rects[index].center();
    let secondary = |pressed| {
        button(
            at,
            egui::PointerButton::Secondary,
            pressed,
            egui::Modifiers::NONE,
        )
    };
    let picked = vec![
        bar.step(list, vec![egui::Event::PointerMoved(at)]),
        bar.step(list, vec![secondary(true)]),
        bar.step(list, vec![secondary(false)]),
        bar.step(list, Vec::new()),
    ];
    assert!(bar.text_rect("Close").is_some(), "the tab menu is open");
    picked
}

/// Clicks the menu entry `entry` of the last frame; returns what each
/// frame picked.
fn click_entry(bar: &mut Bar, list: &[TabView], entry: &str) -> Vec<Option<Command>> {
    let at = bar
        .text_rect(entry)
        .unwrap_or_else(|| panic!("no menu entry {entry:?}"))
        .center();
    click(bar, list, at)
}

#[test]
fn an_open_tab_menu_stays_on_its_tab() {
    let all = five_tabs();
    let mut bar = bar_of(&all);
    let mut picked = open_menu(&mut bar, &all, 3);
    // Tab 1 closes while the menu is open: its tab (id 3) is now at
    // index 2, and the other "zsh" (id 4) slides into index 3.
    let mut closed = all.clone();
    closed.remove(1);
    picked.push(bar.step(&closed, Vec::new()));
    assert!(bar.text_rect("Close").is_some(), "the menu is still open");
    picked.extend(click_entry(&mut bar, &closed, "Close"));
    assert_eq!(commands(picked), vec![Command::CloseTab(TabId::from(3))]);
}

#[test]
fn a_tab_menu_whose_tab_closes_closes() {
    let all = five_tabs();
    let mut bar = bar_of(&all);
    let mut picked = open_menu(&mut bar, &all, 3);
    // The menu's own tab closes; the other "zsh" slides into its place.
    let mut closed = all.clone();
    closed.remove(3);
    picked.push(bar.step(&closed, Vec::new()));
    picked.push(bar.step(&closed, Vec::new()));
    assert!(!egui::Popup::is_any_open(&bar.ui.ctx), "the menu closed");
    assert_eq!(bar.text_rect("Close"), None, "no menu is drawn");
    assert_eq!(commands(picked), Vec::<Command>::new());
}

/// The cached widths and the wrapped rows of a bar.
fn laid_out(
    active: usize,
    status: Option<StatusView>,
    decos: &[TabDeco],
) -> (Vec<f32>, Vec<Vec<usize>>) {
    let bar = draw_bar(active, status, decos);
    (bar.cache.widths.clone(), bar.rows())
}

#[test]
fn every_title_is_measured_in_the_medium_font() {
    // One roomy row keeps the measured widths without redistribution.
    let list = tabs(&TITLES);
    let mut bar = bar_of(&list);
    bar.ui.screen.x = 2000.0;
    bar.step(&list, Vec::new());
    let style = egui::Style::default();
    let size = TextStyle::Button.resolve(&style).size;
    // The medium weight must be wider than the regular one for this to
    // tell the two apart.
    let regular = FontId::proportional(size);
    let wider = TITLES
        .iter()
        .filter(|t| bar.width(t, chrome::medium(size)) > bar.width(t, regular.clone()))
        .count();
    assert!(wider > 0, "Inter Medium must measure wider than Regular");
    for (title, w) in TITLES.iter().zip(&bar.cache.widths) {
        assert_eq!(
            *w,
            tab_width(bar.width(title, chrome::medium(size)), RepoMarker::Dot)
        );
    }
}

#[test]
fn a_branch_label_beside_a_medium_title_neither_overlaps_nor_widens() {
    let branch = "feature/long-branch-name";
    let decos: Vec<TabDeco> = (0..TITLES.len())
        .map(|_| TabDeco {
            branch: Some(branch.to_owned()),
            ..repo_deco()
        })
        .collect();
    let on_first = draw_bar(0, None, &decos);
    let on_third = draw_bar(2, None, &decos);
    assert_eq!(on_first.cache.widths, on_third.cache.widths, "width");
    for (active, bar) in [(0, &on_first), (2, &on_third)] {
        for (i, title) in TITLES.iter().enumerate() {
            let tab = bar.rects[i];
            let (t, b) = (bar.text_in(tab, title), bar.text_in(tab, branch));
            assert!(
                t.right() <= b.left(),
                "tab {i} (active {active}): title ends at {}, label starts at {}",
                t.right(),
                b.left()
            );
            let dot = repo_marker_area(tab, RepoMarker::Dot);
            assert!(
                b.right() <= dot.left(),
                "tab {i} (active {active}): the label ends at {}, the repo dot starts at {}",
                b.right(),
                dot.left()
            );
        }
    }
}

#[test]
fn a_tabs_state_never_changes_the_row_split() {
    let plain = laid_out(0, None, &[]);
    assert!(
        plain.1.len() > 1,
        "the bar must wrap for this to mean anything"
    );
    let tinted: Vec<TabDeco> = (0..10)
        .map(|_| TabDeco {
            branch: None,
            ..repo_deco()
        })
        .collect();
    assert_eq!(laid_out(4, None, &[]), plain, "another tab active");
    assert_eq!(
        laid_out(0, Some(StatusView::NeedsYou), &[]),
        plain,
        "a marker"
    );
    assert_eq!(laid_out(0, None, &tinted), plain, "tints arrive");
}

#[test]
fn only_the_focused_agents_icon_takes_room_before_the_title() {
    use witty_protocol::{AgentView, TabContentView, WireName};

    let mut list = tabs(&["Review"]);
    let id = list[0].focused().unwrap();
    list[0].status = StatusView::Working;
    list[0].layout_mut().unwrap().nodes =
        [LayoutNode::Leaf(id), LayoutNode::Leaf(TerminalId(42))].into();
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let plain = bar.rects[0];
    let title = bar.text_rect("Review").unwrap();
    let mut icon = [[0; 4]; 8];
    icon[0] = [0, 0, 255, 255];
    let agent = AgentView {
        name: WireName::cut("Helper"),
        icon: Some(icon),
        ..Default::default()
    };
    bar.terminals.insert(
        id,
        TerminalView {
            id,
            agent: Some(agent),
            ..Default::default()
        },
    );
    let strokes = |bar: &Bar| {
        let slot = status_slot(bar.rects[0]);
        let end = bar.text_rect("Review").unwrap().left();
        bar.shapes
            .iter()
            .filter(|cs| {
                matches!(&cs.shape, egui::Shape::LineSegment { points, .. }
                if points[0].x >= slot.right() && points[1].x <= end)
            })
            .count()
    };
    bar.step(&list, vec![]);
    let shifted = bar.text_rect("Review").unwrap();
    assert_eq!(shifted.left() - title.left(), 12.0);
    assert_eq!(bar.rects[0].width() - plain.width(), 12.0);
    assert_eq!(strokes(&bar), 1);
    assert!(bar.labels.iter().any(|(l, _)| l.contains("Helper")));
    bar.show_agent_icons = false;
    bar.step(&list, vec![]);
    assert_eq!(bar.rects[0], plain);
    assert_eq!(bar.text_rect("Review").unwrap(), title);
    assert_eq!(strokes(&bar), 0);
    bar.show_agent_icons = true;
    bar.step(&list, vec![]);
    assert_eq!(strokes(&bar), 1);
    let TabContentView::Terminals { focused, .. } = &mut list[0].content else {
        unreachable!()
    };
    *focused = TerminalId(42);
    bar.step(&list, vec![]);
    assert_eq!(strokes(&bar), 0);
    assert_eq!(bar.rects[0], plain);
}

#[test]
fn tab_message_comes_from_the_loudest_terminal() {
    let t = TerminalId::from;
    let mut tab = TabView::default();
    tab.layout_mut().expect("terminal tab").nodes = [
        LayoutNode::Leaf(t(1)),
        LayoutNode::Leaf(t(2)),
        LayoutNode::Leaf(t(3)),
    ]
    .into();
    tab.status = StatusView::NeedsYou;
    let view = |n: u64, status, msg: Option<&str>| {
        let mut v = TerminalView::default();
        v.id = t(n);
        v.status = status;
        v.status_msg = msg.map(witty_protocol::WireText::cut);
        (t(n), v)
    };
    let terms: HashMap<_, _> = [
        view(1, StatusView::Working, Some("thinking")),
        view(2, StatusView::NeedsYou, None),
        view(3, StatusView::NeedsYou, Some("allow rm?")),
    ]
    .into();
    assert_eq!(tab_message(&tab, &terms), Some("allow rm?"));
    tab.status = StatusView::Done;
    assert_eq!(tab_message(&tab, &terms), None);
}

fn labels(decos: &[TabDeco]) -> cache::Labels<'_, '_> {
    cache::Labels {
        home: None,
        decos,
        has_icon: &|_| false,
        browser_path: &|_| None,
    }
}

/// Tabs fitting a longest tab `max_width` wide, their repo marked by a dot.
fn dot(max_width: f32) -> Fit {
    Fit {
        max_width,
        marker: RepoMarker::Dot,
    }
}

fn tab_rows(widths: &[f32], available: f32, style: TabStyle) -> Vec<Vec<usize>> {
    tab_rows_led(widths, available, 0.0, style)
}

/// [`tab_rows`] with row one's first `first_inset` points taken by a lead.
fn tab_rows_led(
    widths: &[f32],
    available: f32,
    first_inset: f32,
    style: TabStyle,
) -> Vec<Vec<usize>> {
    let (mut order, mut rows) = (Vec::new(), Vec::new());
    tab_rows_into(
        widths,
        available,
        available,
        first_inset,
        style,
        &mut order,
        &mut rows,
    );
    rows.iter().map(|r| order[r.clone()].to_vec()).collect()
}

/// `title` cut as the tab bar cuts a tab without a branch label at the
/// default longest tab, every character one point wide.
fn short_title(title: &str) -> String {
    let mut s = String::new();
    short_title_into(
        title,
        TAB_MAX_WIDTH_DEFAULT - fixed_w(RepoMarker::Dot),
        |_| 1.0,
        &mut s,
    );
    s
}

fn tabs(titles: &[&str]) -> Vec<TabView> {
    titles
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut v = TabView::default();
            v.id = TabId::from(u64::try_from(i).unwrap());
            v.title = witty_protocol::WireChars::cut(*t);
            v
        })
        .collect()
}

/// `n` tabs titled "tab 0", "tab 1", …, ids 0 to `n - 1`.
fn numbered(n: usize) -> Vec<TabView> {
    let titles: Vec<String> = (0..n).map(|i| format!("tab {i}")).collect();
    tabs(&titles.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Steps `bar` over `list` for half a second of egui's clock, long
/// enough for a scroll's animation to end.
fn settle(bar: &mut Bar, list: &[TabView]) {
    for _ in 0..30 {
        bar.step(list, Vec::new());
    }
}

/// Whether the last frame drew tab `i` wholly inside the window and
/// left of "+ New": none of it scrolled out of sight.
fn shown_before_new(bar: &Bar, i: usize) -> bool {
    let new = bar.text_rect("+ New").expect("\"+ New\" is drawn");
    let tab = bar.rects[i];
    tab.is_positive()
        && tab.width() >= bar.cache.widths[i] - GAP - 0.5
        && tab.left() >= 0.0
        && tab.right() <= new.left().min(bar.ui.screen.x)
}

/// A mouse wheel turn that moves the content by `delta` points.
fn wheel(delta: egui::Vec2) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn scroll_style_shows_the_active_tab_and_the_new_button() {
    let all = numbered(40);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    bar.active = 35;
    settle(&mut bar, &all);
    assert!(
        shown_before_new(&bar, 35),
        "the active tab is shown: {:?}",
        bar.rects[35]
    );
    let new = bar.text_rect("+ New").expect("\"+ New\" is drawn");
    assert!(
        new.right() <= bar.ui.screen.x,
        "\"+ New\" is in the window: {new:?}"
    );

    // The user scrolls back to the first tabs: the active tab, which did
    // not change, is not pulled back into view.
    bar.step(
        &all,
        vec![egui::Event::PointerMoved(pos2(100.0, TAB_H / 2.0))],
    );
    for _ in 0..10 {
        bar.step(&all, vec![wheel(vec2(1000.0, 0.0))]);
    }
    settle(&mut bar, &all);
    assert!(shown_before_new(&bar, 0), "scrolled back to the first tab");
    let new = bar.text_rect("+ New").expect("\"+ New\" is drawn");
    assert!(
        new.right() <= bar.ui.screen.x,
        "\"+ New\" is in the window at the first tabs: {new:?}"
    );
    assert!(
        !shown_before_new(&bar, 35),
        "the active tab is scrolled away"
    );
    settle(&mut bar, &all);
    assert!(!shown_before_new(&bar, 35), "and stays away");

    // Another tab becoming active is brought into view.
    bar.active = 39;
    settle(&mut bar, &all);
    assert!(
        shown_before_new(&bar, 39),
        "the new active tab is shown: {:?}",
        bar.rects[39]
    );
    let new = bar.text_rect("+ New").expect("\"+ New\" is drawn");
    assert!(
        new.right() <= bar.ui.screen.x,
        "\"+ New\" stays in the window"
    );
}

#[test]
fn the_tab_bar_keeps_its_height_when_a_tab_overflows() {
    // In the chrome's style, whose scroll bars take room beside a list
    // that overflows: the tab bar's must not.
    let mut bar = chrome_bar();
    let mut n = 1;
    let fit = numbered(n);
    settle(&mut bar, &fit);
    let height = bar.height;
    assert!(height > 0.0);
    // Add tabs until one is scrolled out of sight.
    while (0..n).all(|i| shown_before_new(&bar, i)) {
        n += 1;
        assert!(n < 200, "the tabs never overflowed");
        let more = numbered(n);
        settle(&mut bar, &more);
        assert_eq!(bar.height, height, "{n} tabs");
    }
    assert!(n > 2, "a tab was added before the bar overflowed");
}

#[test]
fn a_drop_on_the_new_button_lands_beside_a_tab_in_view() {
    // Scroll style with more tabs than fit: tabs are scrolled out of
    // sight behind "+ New". A drop on it goes after the last tab the
    // user can see, as a drop past a row's last tab does.
    let all = numbered(40);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let new = bar.text_rect("+ New").expect("\"+ New\" is drawn");
    let seen = (0..all.len())
        .filter(|&i| bar.rects[i].is_positive() && bar.rects[i].right() <= new.left())
        .max()
        .expect("a tab is in view");
    assert!(
        seen < 20,
        "tabs are scrolled out of sight: tab {seen} is the last in view"
    );
    // The right end of the button, over tabs hidden behind it.
    let at = pos2(bar.ui.screen.x - 2.0, new.center().y);
    let moved = drop_at(&mut bar, &all, 1, at);
    assert_eq!(
        moved,
        vec![Command::MoveTab {
            tab: TabId::from(1),
            to: seen
        }]
    );
}

#[test]
fn wrap_style_puts_the_new_buttons_after_the_last_tab() {
    let all = numbered(10);
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    // Narrow enough that the first row holds one tab more at the bar's
    // full width than it would beside the buttons.
    bar.ui.screen = vec2(680.0, 400.0);
    settle(&mut bar, &all);
    let rows = bar.rows();
    assert_eq!(rows.len(), 2, "two rows: {rows:?}");
    let w = &bar.cache.widths;
    let sum = |row: &[usize]| row.iter().map(|&i| w[i]).sum::<f32>();
    let next = w[rows[1][0]];
    assert!(
        sum(&rows[0]) + next > bar.ui.screen.x,
        "the first row takes the bar's full width: {rows:?}"
    );
    assert!(
        sum(&rows[0]) > bar.ui.screen.x - PINNED_W,
        "the first row reaches under the buttons' column, for this to mean anything"
    );
    assert!(
        sum(&rows[1]) <= bar.ui.screen.x - PINNED_W,
        "the bottom row leaves room"
    );
    let plus = bar.labeled("New Tab").expect("the + button is named");
    let list = bar
        .labeled("New Tab with Profile")
        .expect("the ▾ button is named");
    let bottom = bar.rects[9];
    for (name, r) in [("+", plus), ("▾", list)] {
        assert_eq!(r.top(), bottom.top(), "{name} is on the bottom row's line");
        assert_eq!(r.height(), TAB_H, "{name}");
    }
    assert_eq!(plus.width(), TAB_H, "+ is square");
    assert!(
        list.left() >= plus.right() && list.width() <= 24.0,
        "{list:?}"
    );
    assert!(
        (plus.left() - (bottom.right() + GAP)).abs() < 0.5,
        "+ follows the last tab: {plus:?} after {bottom:?}"
    );
    assert!(
        list.right() < bar.ui.screen.x - 10.0,
        "not at the bar's right end: {list:?}"
    );
    // The + is the bare glyph, centred in its half of the one control.
    let glyph = bar.text_rects("+");
    assert!(
        glyph.len() == 1 && plus.contains_rect(glyph[0]),
        "the + glyph: {glyph:?} in {plus:?}"
    );
    let picked = click(&mut bar, &all, plus.center());
    assert_eq!(commands(picked), vec![Command::NewTab]);
    let picked = click(&mut bar, &all, list.center());
    bar.step(&all, Vec::new());
    assert_eq!(commands(picked), Vec::<Command>::new());
    assert!(
        bar.text_rect("New Window").is_some(),
        "the ▾ opens the profile list"
    );
}

/// While a tab is dragged, Wrap style's buttons wait at the bar's right
/// end, where the reflowed rows leave room (`Bounds::last_width`), and come
/// back after the last tab once it is dropped.
#[test]
fn a_wrap_style_drag_moves_the_new_buttons_to_the_right_end() {
    let all = numbered(3);
    let mut bar = bar_of(&all);
    let rest = bar.labeled("New Tab").expect("the + button is named");
    assert!(
        rest.right() < bar.ui.screen.x - PINNED_W,
        "+ follows the tabs at rest: {rest:?}"
    );
    let at = front(bar.rects[0]);
    let mut picked = start_drag(&mut bar, &all, 2, at);
    let list = bar
        .labeled("New Tab with Profile")
        .expect("the ▾ button is named");
    assert!(
        (list.right() - bar.ui.screen.x).abs() < 0.5,
        "right-aligned while dragging: {list:?}"
    );
    picked.extend(release(&mut bar, &all, at));
    assert_eq!(
        commands(picked),
        vec![Command::MoveTab {
            tab: TabId::from(2),
            to: 0
        }]
    );
    settle(&mut bar, &all);
    let plus = bar.labeled("New Tab").expect("the + button is named");
    assert!(
        (plus.left() - rest.left()).abs() < 0.5,
        "+ is back after the last tab: {plus:?}"
    );
}

#[test]
fn scrolled_wrap_rows_keep_the_new_buttons_in_view() {
    // With switching off a plain wheel scrolls the rows; with it on,
    // Shift+wheel does.
    for (switching, modifiers) in [
        (false, egui::Modifiers::NONE),
        (true, egui::Modifiers::SHIFT),
    ] {
        scrolled_wrap_rows_keep_the_new_buttons_in_view_with(switching, modifiers);
    }
}

/// [`scrolled_wrap_rows_keep_the_new_buttons_in_view`] with the wheel
/// switching tabs or not (`switching`), the scroll's wheel turned with
/// `modifiers` held.
fn scrolled_wrap_rows_keep_the_new_buttons_in_view_with(
    switching: bool,
    modifiers: egui::Modifiers,
) {
    let all = numbered(40);
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.wheel_switches = switching;
    settle(&mut bar, &all);
    let max_height = bar.ui.screen.y / 3.0;
    // The rows' most height, with half a point for rounding.
    let area = Rect::from_min_max(pos2(0.0, 0.0), pos2(bar.ui.screen.x, max_height)).expand(0.5);
    assert!(
        !bar.rects[39].is_positive(),
        "the rows scroll, for this to mean anything"
    );
    // At the first rows: the buttons sit on the bottom visible row's line.
    let seen_bottom = bar
        .rects
        .iter()
        .filter(|r| r.is_positive())
        .map(Rect::bottom)
        .fold(f32::MIN, f32::max);
    for (name, r) in [
        ("+", bar.labeled("New Tab")),
        ("▾", bar.labeled("New Tab with Profile")),
    ] {
        let r = r.unwrap_or_else(|| panic!("{name} is named"));
        assert!(area.contains_rect(r), "{name} {r:?} is in the bar {area:?}");
        assert!(
            (r.bottom() - seen_bottom).abs() < 0.5,
            "{name} {r:?} is on the bottom visible row (ending {seen_bottom})"
        );
    }
    // A drop there is not beside a tab covered by the buttons.
    let plus = bar.labeled("New Tab").expect("+");
    for (i, t) in bar.rects.iter().enumerate() {
        assert!(
            !t.is_positive() || !t.intersects(plus),
            "tab {i}'s part in view {t:?} is under the + {plus:?}"
        );
    }
    // Scrolled to the last row: the buttons are on its line.
    bar.step(
        &all,
        vec![egui::Event::PointerMoved(pos2(100.0, TAB_H / 2.0))],
    );
    let down = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -1000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    };
    for _ in 0..10 {
        assert_eq!(
            bar.step(&all, vec![down.clone()]),
            None,
            "switching {switching}"
        );
    }
    settle(&mut bar, &all);
    assert!(
        bar.rects[39].is_positive(),
        "switching {switching}: scrolled to the last tab"
    );
    let plus = bar.labeled("New Tab").expect("+");
    assert!(area.contains_rect(plus), "{plus:?} is in the bar");
    assert_eq!(plus.top(), bar.rects[39].top(), "on the bottom row's line");
    let picked = click(&mut bar, &all, plus.center());
    assert_eq!(commands(picked), vec![Command::NewTab]);
}

#[test]
fn only_scroll_style_draws_the_text_new_button() {
    let all = numbered(5);
    let mut scroll = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut scroll, &all);
    assert!(scroll.text_rect("+ New").is_some(), "Scroll: \"+ New\"");
    assert_eq!(scroll.text_rect("+"), None, "Scroll: no bare +");
    assert!(scroll.labeled("New Tab").is_some(), "Scroll: named New Tab");
    let mut wrap = Bar::new(TabStyle::Wrap, &[]);
    settle(&mut wrap, &all);
    assert_eq!(wrap.text_rect("+ New"), None, "Wrap: no \"+ New\"");
    assert!(wrap.text_rect("+").is_some(), "Wrap: the bare +");
    // One control: the same names in both styles.
    assert!(wrap.labeled("New Tab").is_some(), "Wrap: named New Tab");
}

#[test]
fn tab_rows_into_reuses_capacity() {
    let (mut order, mut rows) = (Vec::new(), Vec::new());
    let w = [50.0; 6];
    tab_rows_into(&w, 120.0, 120.0, 0.0, TabStyle::Wrap, &mut order, &mut rows);
    let (o, r) = (order.as_ptr(), rows.as_ptr());
    tab_rows_into(&w, 120.0, 120.0, 0.0, TabStyle::Wrap, &mut order, &mut rows);
    assert_eq!((order.as_ptr(), rows.as_ptr()), (o, r));
    assert_eq!(rows, vec![0..2, 2..4, 4..6]);
}

#[test]
#[allow(clippy::cast_precision_loss)] // test: char counts stand in for pixel widths
fn cache_refreshes_only_on_change() {
    let mut cache = TabBarCache::default();
    let mut t = tabs(&["zsh", "vim"]);
    let max = TAB_MAX_WIDTH_DEFAULT;
    assert!(cache.refresh(
        &t,
        labels(&[]),
        1,
        dot(max),
        |s| s.chars().count() as f32,
        |_| 1.0
    ));
    let p = cache.titles[0].as_ptr();
    assert!(!cache.refresh(
        &t,
        labels(&[]),
        1,
        dot(max),
        |_| panic!("measured when unchanged"),
        |_| panic!("cut when unchanged")
    ));
    assert_eq!(cache.titles[0].as_ptr(), p);
    t[1].title = witty_protocol::WireName::cut("nvim");
    assert!(cache.refresh(
        &t,
        labels(&[]),
        1,
        dot(max),
        |s| s.chars().count() as f32,
        |_| 1.0
    ));
    assert_eq!(cache.titles[1], "nvim");
    assert!(
        cache.refresh(
            &t,
            labels(&[]),
            2,
            dot(max),
            |s| s.chars().count() as f32,
            |_| 1.0
        ),
        "font change"
    );
    t.pop();
    assert!(cache.refresh(
        &t,
        labels(&[]),
        2,
        dot(max),
        |s| s.chars().count() as f32,
        |_| 1.0
    ));
    assert_eq!(cache.titles.len(), 1);
}

#[test]
#[allow(clippy::cast_precision_loss)] // test: char counts stand in for pixel widths
fn cache_remeasures_when_a_branch_label_changes() {
    let measure = |s: &str| s.chars().count() as f32;
    let mut cache = TabBarCache::default();
    let t = tabs(&["zsh"]);
    let deco = |b: Option<&str>| TabDeco {
        branch: b.map(str::to_owned),
        ..TabDeco::default()
    };
    let max = TAB_MAX_WIDTH_DEFAULT;
    assert!(cache.refresh(&t, labels(&[deco(None)]), 1, dot(max), measure, |_| 1.0));
    let bare = cache.widths[0];
    assert!(cache.refresh(
        &t,
        labels(&[deco(Some("main"))]),
        1,
        dot(max),
        measure,
        |_| 1.0
    ));
    assert_eq!(cache.widths[0], bare + PAD / 2.0 + 4.0, "label measured");
    assert_eq!(cache.branches[0], "main");
    assert!(!cache.refresh(
        &t,
        labels(&[deco(Some("main"))]),
        1,
        dot(max),
        |_| panic!("unchanged"),
        |_| panic!("unchanged")
    ));
    assert!(cache.refresh(
        &t,
        labels(&[deco(Some("feature"))]),
        1,
        dot(max),
        measure,
        |_| 1.0
    ));
    assert_eq!(cache.widths[0], bare + PAD / 2.0 + 7.0);
    assert!(
        cache.refresh(&t, labels(&[]), 1, dot(max), measure, |_| 1.0),
        "decoration gone"
    );
    assert_eq!(cache.widths[0], bare);
}

#[test]
fn generated_tabs_show_git_branch_or_file_path_and_respect_custom_titles() {
    use witty_protocol::{GitPageView, TabContentView, WirePath};
    let mut list = tabs(&[
        "Git · repo",
        "Git · b/work/repo",
        "Git · review",
        "Git · repo",
    ]);
    for tab in &mut list[..3] {
        tab.content = TabContentView::Git {
            folder: WirePath::new("/src/b/work/repo"),
            source: None,
            page: GitPageView::History,
        };
    }
    list[2].custom_title = true;
    let decos = vec![
        TabDeco {
            branch: Some("topic".into()),
            ..Default::default()
        };
        list.len()
    ];
    let mut cache = TabBarCache::default();
    let refresh = |tabs: &[TabView], cache: &mut TabBarCache| {
        cache.refresh(
            tabs,
            labels(&decos),
            1,
            dot(TAB_MAX_WIDTH_DEFAULT),
            |s| s.chars().map(|_| 1.).sum(),
            |_| 1.,
        )
    };
    assert!(refresh(&list, &mut cache));
    assert_eq!(
        cache.titles,
        ["Git · topic", "Git · topic", "Git · review", "Git · repo"]
    );
    assert_eq!(cache.branches, ["", "", "topic", "topic"]);
    assert_eq!(cache.widths[0], cache.widths[1]);
    assert!(cache.widths[0] < cache.widths[3]);
    for tab in &mut list[..3] {
        if let TabContentView::Git { page, .. } = &mut tab.content {
            *page = GitPageView::Browser;
        }
    }
    assert!(refresh(&list, &mut cache));
    assert_eq!(
        cache.titles,
        [
            "Files · /src/b/work/repo",
            "Files · /src/b/work/repo",
            "Git · review",
            "Git · repo"
        ]
    );
    assert_eq!(cache.branches, ["", "", "topic", "topic"]);
    if let TabContentView::Git { folder, .. } = &mut list[0].content {
        *folder = WirePath::new(format!("/src/{}/repo", "long/".repeat(160)));
    }
    assert!(refresh(&list, &mut cache));
    assert!(cache.titles[0].starts_with("Files · …"));
    assert!(cache.titles[0].ends_with("/repo"));
    if let TabContentView::Git { folder, .. } = &mut list[0].content {
        *folder = None;
    }
    assert!(refresh(&list, &mut cache));
    assert_eq!(cache.titles[0], "Files");
    list[0].content = list[3].content.clone();
    assert!(refresh(&list, &mut cache));
    assert_eq!(cache.titles[0], "Git · repo");
}

#[test]
fn wrap_puts_overflow_on_next_row() {
    assert_eq!(
        tab_rows(&[50.0, 50.0, 50.0], 120.0, TabStyle::Wrap),
        vec![vec![0, 1], vec![2]]
    );
    // An exact fit stays on the row.
    assert_eq!(
        tab_rows(&[60.0, 60.0], 120.0, TabStyle::Wrap),
        vec![vec![0, 1]]
    );
    // A tab wider than the bar gets a row of its own.
    assert_eq!(
        tab_rows(&[50.0, 300.0, 50.0], 120.0, TabStyle::Wrap),
        vec![vec![0], vec![1], vec![2]]
    );
}

#[test]
fn scroll_style_is_single_row() {
    assert_eq!(
        tab_rows(&[50.0; 5], 120.0, TabStyle::Scroll),
        vec![vec![0, 1, 2, 3, 4]]
    );
}

#[test]
fn long_titles_are_cut_and_empty_ones_named() {
    assert_eq!(short_title(""), "Terminal");
    assert_eq!(short_title("zsh"), "zsh");
    // An empty title's name is cut to its room like any title.
    let mut s = String::new();
    short_title_into("", 5.0, |_| 1.0, &mut s);
    assert_eq!(s, "Term…");
    let long = "é".repeat(500);
    let cut = short_title(&long);
    // One point a character: the cut keeps the 448-point room less 1, then "…".
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // test: a small whole number
    let kept = (TAB_MAX_WIDTH_DEFAULT - fixed_w(RepoMarker::Dot)) as usize - 1;
    assert_eq!(cut, format!("{}…", "é".repeat(kept)));
}

/// A bar in the chrome's style (its `Button` size is the one
/// [`TAB_MAX_WIDTH_DEFAULT`] is set for), wide enough for any one tab, in
/// Scroll style.
fn chrome_bar() -> Bar {
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    chrome::apply_style(&bar.ui.ctx, &bar.colors);
    bar.ui.screen = vec2(1600.0, 400.0);
    bar
}

/// A [`chrome_bar`] after `tabs` drew for two frames.
fn wide_bar(tabs: &[TabView]) -> Bar {
    let mut bar = chrome_bar();
    bar.step(tabs, Vec::new());
    bar.step(tabs, Vec::new());
    bar
}

#[test]
fn a_32_letter_latin_title_is_not_cut() {
    let typical = "cargo test --workspace --all-tgt";
    assert_eq!(typical.chars().count(), 32);
    for title in [
        "W".repeat(32),
        "M".repeat(32),
        "m".repeat(32),
        typical.to_owned(),
    ] {
        let bar = wide_bar(&tabs(&[&title]));
        assert_eq!(bar.cache.titles[0], title);
        assert!(bar.text_rect(&title).is_some(), "{title} drawn whole");
    }
    // A longer one still shows the 32 letters a count-based cut showed.
    let bar = wide_bar(&tabs(&[&"W".repeat(40)]));
    assert_eq!(bar.cache.titles[0], format!("{}…", "W".repeat(32)));
}

#[test]
fn the_cut_is_the_same_on_two_frames() {
    let long = format!("{}{}", "build ".repeat(20), "中文".repeat(20));
    let t = tabs(&[&long]);
    let mut bar = chrome_bar();
    bar.step(&t, Vec::new());
    let first = bar.cache.titles[0].clone();
    assert!(first.ends_with('…') && first.len() < long.len(), "{first}");
    assert!(bar.text_rect(&first).is_some());
    bar.step(&t, Vec::new());
    assert_eq!(bar.cache.titles[0], first);
    assert!(bar.text_rect(&first).is_some());
    // The second frame cut nothing: the cache is current for the bar's font.
    let (font_key, max) = (bar.cache.font_key, bar.cache.max_width);
    assert!(!bar.cache.refresh(
        &t,
        labels(&[]),
        font_key,
        dot(max),
        |_| panic!("measured again"),
        |_| panic!("cut again")
    ));
}

#[test]
#[allow(clippy::cast_precision_loss)] // test: char counts stand in for pixel widths
fn a_new_longest_tab_cuts_again() {
    let long = format!("{}{}", "build ".repeat(20), "中文".repeat(20));
    let t = tabs(&[&long]);
    let mut bar = wide_bar(&t);
    let first = bar.cache.titles[0].clone();
    let (font_key, max) = (bar.cache.font_key, bar.cache.max_width);
    assert_eq!(max, TAB_MAX_WIDTH_DEFAULT, "the cap in a 1600-wide bar");
    assert!(!bar.cache.refresh(
        &t,
        labels(&[]),
        font_key,
        dot(max),
        |_| panic!("measured with the same longest tab"),
        |_| panic!("cut with the same longest tab")
    ));
    assert!(bar.cache.refresh(
        &t,
        labels(&[]),
        font_key,
        dot(200.0),
        |s| s.chars().count() as f32,
        |_| 1.0
    ));
    assert_ne!(bar.cache.titles[0], first, "cut again");
    // Through the bar: a new setting re-cuts on the next frame.
    bar.max_width = 300.0;
    bar.step(&t, Vec::new());
    let cut = bar.cache.titles[0].clone();
    assert!(cut.ends_with('…') && cut.len() < first.len(), "{cut}");
    assert!(
        bar.cache.widths[0] - GAP <= 300.0,
        "{}",
        bar.cache.widths[0]
    );
    assert!(bar.text_rect(&cut).is_some());
}

#[test]
fn split_room_shares_the_text_room() {
    for ((title, branch), want) in [
        ((40.0, 30.0), (40.0, 30.0)),
        ((80.0, 30.0), (70.0, 30.0)),
        ((30.0, 90.0), (30.0, 70.0)),
        ((80.0, 90.0), (50.0, 50.0)),
        ((0.0, 0.0), (0.0, 0.0)),
    ] {
        assert_eq!(split_room(100.0, title, branch), want, "{title}, {branch}");
    }
    // The title keeps its floor, the whole text room at the narrowest
    // longest tab (or the budget, when that is less): the label gets the rest.
    assert_eq!(TITLE_FLOOR, TAB_MAX_WIDTH_MIN - fixed_w(RepoMarker::Dot));
    assert_eq!(TITLE_FLOOR, 42.0);
    for (budget, (title, branch), want) in [
        (42.0, (200.0, 200.0), (42.0, 0.0)),
        (60.0, (200.0, 200.0), (42.0, 18.0)),
        (60.0, (200.0, 20.0), (42.0, 18.0)),
        (60.0, (20.0, 200.0), (20.0, 40.0)),
        (30.0, (200.0, 200.0), (30.0, 0.0)),
    ] {
        assert_eq!(
            split_room(budget, title, branch),
            want,
            "{budget}: {title}, {branch}"
        );
    }
    for budget in [f32::NAN, f32::INFINITY, -5.0] {
        assert_eq!(split_room(budget, 40.0, 30.0), (0.0, 0.0), "{budget}");
    }
}

#[test]
#[allow(clippy::cast_precision_loss)] // test: char counts stand in for pixel widths
fn a_dropped_label_gives_its_room_to_the_title() {
    let measure = |s: &str| s.chars().count() as f32;
    let mut cache = TabBarCache::default();
    let t = tabs(&[&"x".repeat(500)]);
    let deco = [TabDeco {
        branch: Some("main".to_owned()),
        tint: None,
        ..TabDeco::default()
    }];
    // Budget 46: the title keeps its floor of 42, which leaves the label 4,
    // less than its lead and "…" (8): the label goes, the title takes 46.
    assert!(cache.refresh(
        &t,
        labels(&deco),
        1,
        dot(fixed_w(RepoMarker::Dot) + 46.0),
        measure,
        |_| 1.0
    ));
    assert_eq!(cache.branches[0], "");
    assert_eq!(cache.titles[0], format!("{}…", "x".repeat(45)));
    assert_eq!(cache.widths[0], tab_width(46.0, RepoMarker::Dot));
}

/// The default longest tab keeps the title room the bar had before the
/// setting: set so no Latin title shows fewer than the 32 letters a
/// count-based cut showed: 32 of Inter Medium's widest Latin letter at the
/// `Button` size (13.5 pt), "W" at 13.54 pt, is 433.3, and "…" (12.29) after
/// them makes 445.6, rounded up to 448. The tab's fixed parts in dot mode
/// (padding, the status slot, the repo dot's room and the close button)
/// add 77.
#[test]
fn the_default_keeps_the_448_point_title_room() {
    assert_eq!(fixed_w(RepoMarker::Dot), 77.0);
    assert_eq!(TAB_MAX_WIDTH_DEFAULT - fixed_w(RepoMarker::Dot), 448.0);
}

/// A title of `n` lowercase letters.
fn letters(n: usize) -> String {
    ('a'..='z').cycle().take(n).collect()
}

/// The branch label of "feature/" and 40 letters, as a tab gets it: cut to
/// 24 characters and "…" (see [`crate::context::branch_label`]).
fn long_branch() -> String {
    let name = format!("feature/{}", letters(40));
    crate::context::branch_label(&BranchView::Named(witty_protocol::WireChars::cut(name)))
        .expect("a named branch has a label")
}

#[test]
fn no_tab_is_wider_than_the_longest_tab() {
    let t = tabs(&[&letters(300), ""]);
    let branch = long_branch();
    assert_eq!(branch.chars().count(), 25, "{branch}");
    for max in [119.0, 200.0, 525.0, 1200.0] {
        let mut bar = chrome_bar();
        // Both tabs must be wholly visible beside the picker and New.
        bar.ui.screen.x = 1800.0;
        let deco = TabDeco {
            branch: Some(branch.clone()),
            tint: Some(witty_config::Rgb(200, 80, 80)),
            ..TabDeco::default()
        };
        bar.decos = vec![deco; t.len()];
        bar.max_width = max;
        bar.step(&t, Vec::new());
        bar.step(&t, Vec::new());
        assert!(bar.cache.titles[0].ends_with('…'), "max {max}");
        // Tab 1's title is empty: it shows "Terminal", cut like any title.
        for i in 0..t.len() {
            let w = bar.cache.widths[i] - GAP;
            assert!(w <= max, "max {max}, tab {i}: the tab is {w} wide");
            let tab = bar.rects[i];
            assert!(
                tab.width() <= max + 0.01,
                "max {max}, tab {i}: drawn {tab:?}"
            );
            let (title, label) = (&bar.cache.titles[i], &bar.cache.branches[i]);
            let t_rect = bar.text_in(tab, title);
            assert!(
                t_rect.left() >= tab.left() + PAD,
                "max {max}, tab {i}: the title starts at {}",
                t_rect.left()
            );
            let end = if label.is_empty() {
                t_rect.right()
            } else {
                assert_ne!(title, label, "max {max}, tab {i}: tell them apart");
                let b = bar.text_in(tab, label);
                assert!(
                    t_rect.right() <= b.left(),
                    "max {max}, tab {i}: title ends at {}, label starts at {}",
                    t_rect.right(),
                    b.left()
                );
                b.right()
            };
            assert!(
                end <= repo_marker_area(tab, RepoMarker::Dot).left(),
                "max {max}, tab {i}: the text ends at {end}, the repo dot starts at {}",
                repo_marker_area(tab, RepoMarker::Dot).left()
            );
        }
    }
}

#[test]
fn a_tab_is_never_wider_than_the_bar() {
    let t = tabs(&[&letters(300), "zsh"]);
    for style in [TabStyle::Wrap, TabStyle::Scroll] {
        let mut bar = Bar::new(style, &[]);
        bar.max_width = 1200.0;
        bar.step(&t, Vec::new());
        bar.step(&t, Vec::new());
        // The scrolling strip ends at All tabs. Wrapped rows before
        // the last can use the whole bar.
        let row = if style == TabStyle::Scroll {
            bar.labeled("All tabs").unwrap().left()
        } else {
            bar.ui.screen.x
        };
        for (i, w) in bar.cache.widths.iter().enumerate() {
            assert!(
                w - GAP <= row + 0.01,
                "{style:?}: tab {i} is {} wide, its row {row}",
                w - GAP
            );
        }
        assert!(
            bar.rects[0].right() <= row + 0.01,
            "{style:?}: {:?} past {row}",
            bar.rects[0]
        );
        if style == TabStyle::Wrap {
            // The bar's width caps it, not the default.
            assert!(bar.cache.widths[0] - GAP > TAB_MAX_WIDTH_DEFAULT);
        }
    }
}

#[test]
fn in_wrap_style_a_lone_long_last_tab_clears_the_new_buttons() {
    // Both together exceed the one-row shrink allowance.
    let t = tabs(&[&letters(30), &letters(300)]);
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.max_width = 1200.0;
    settle(&mut bar, &t);
    assert_eq!(bar.rows(), vec![vec![0], vec![1]], "the long tab is alone");
    let tab = resting(&bar, 1);
    for name in ["New Tab", "New Tab with Profile"] {
        let b = bar
            .labeled(name)
            .unwrap_or_else(|| panic!("{name} is named"));
        assert!(
            b.left() >= tab.right(),
            "{name} {b:?} is drawn over the tab {tab:?}"
        );
    }
    assert_eq!(bar.rects[1], tab, "none of the tab is covered");
    assert!(close_rect(tab).right() <= bar.ui.screen.x - PINNED_W);
}

#[test]
fn at_119_a_tab_shows_some_of_its_title() {
    let t = tabs(&[&"W".repeat(300)]);
    let mut bar = chrome_bar();
    bar.max_width = 119.0;
    bar.step(&t, Vec::new());
    bar.step(&t, Vec::new());
    let cut = bar.cache.titles[0].clone();
    assert!(cut.ends_with('…') && cut.chars().count() >= 2, "{cut:?}");
    assert!(bar.text_rect(&cut).is_some(), "{cut:?} drawn");
    assert!(bar.cache.widths[0] - GAP <= 119.0);
    // Beside a long branch label too, even a title whose first letter is
    // wide.
    let t = tabs(&[&"W".repeat(300), "~/src/witty", "", "Terminal"]);
    let mut bar = chrome_bar();
    bar.max_width = 119.0;
    bar.decos = vec![
        TabDeco {
            branch: Some(long_branch()),
            tint: None,
            ..TabDeco::default()
        };
        t.len()
    ];
    bar.step(&t, Vec::new());
    bar.step(&t, Vec::new());
    for (i, cut) in bar.cache.titles.iter().enumerate() {
        assert!(
            cut.ends_with('…') && cut.chars().count() >= 2,
            "tab {i}: {cut:?}"
        );
        assert!(bar.cache.widths[i] - GAP <= 119.0, "tab {i}");
    }
}

#[test]
fn no_tabs_give_no_rows() {
    assert_eq!(
        tab_rows(&[], 100.0, TabStyle::Wrap),
        Vec::<Vec<usize>>::new()
    );
    assert_eq!(
        tab_rows(&[], 100.0, TabStyle::Scroll),
        Vec::<Vec<usize>>::new()
    );
}

/// A wheel turn of whole lines (a mouse's notches), `delta` lines, with
/// `modifiers` held: (0, −1) is one notch down.
fn notches(delta: egui::Vec2, modifiers: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    }
}

/// One plain notch down: toward the next tab.
fn notch_down() -> egui::Event {
    notches(vec2(0.0, -1.0), egui::Modifiers::NONE)
}

/// Moves the pointer to `at`, sends `wheel` there, then steps `bar` for
/// half a second of egui's clock (a scroll's animation ends); returns the
/// commands given.
fn wheel_at(bar: &mut Bar, list: &[TabView], at: egui::Pos2, wheel: egui::Event) -> Vec<Command> {
    let mut picked = vec![
        bar.step(list, vec![egui::Event::PointerMoved(at)]),
        bar.step(list, vec![wheel]),
    ];
    for _ in 0..30 {
        picked.push(bar.step(list, Vec::new()));
    }
    commands(picked)
}

/// Where tab `i` rests (scrolled, not cut to the part in view).
fn resting(bar: &Bar, i: usize) -> Rect {
    bar.cache.placed[i].rect
}

/// A Wrap bar 520 × 150 (its rows get 50 points: one row in view) of 60
/// tabs, tab `active` active, settled. At 520 points the first row's tabs
/// end left of the "+" and "▾" buttons, which sit on the row in view.
fn overflowing_wrap(active: usize) -> (Bar, Vec<TabView>) {
    let all = numbered(60);
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.ui.screen = vec2(520.0, 150.0);
    bar.active = active;
    settle(&mut bar, &all);
    assert!(
        bar.rows().len() > 2 && !bar.rects[if active == 0 { 59 } else { 0 }].is_positive(),
        "the rows overflow, for this to mean anything"
    );
    (bar, all)
}

#[test]
fn a_notch_over_the_bar_selects_the_next_tab() {
    let all = five_tabs();
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let at = bar.rects[0].center();
    // At the first tab, the wheel up goes nowhere.
    let up = notches(vec2(0.0, 1.0), egui::Modifiers::NONE);
    assert_eq!(wheel_at(&mut bar, &all, at, up), vec![]);
    assert_eq!(
        wheel_at(&mut bar, &all, at, notch_down()),
        vec![Command::SelectTab(TabId::from(1))]
    );
}

#[test]
fn the_wheel_off_the_bar_or_with_switching_off_selects_nothing() {
    let all = five_tabs();
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let below = pos2(300.0, 300.0);
    assert!(!bar.rects.iter().any(|r| r.contains(below)), "off the bar");
    assert_eq!(wheel_at(&mut bar, &all, below, notch_down()), vec![]);
    bar.wheel_switches = false;
    let at = bar.rects[0].center();
    assert_eq!(wheel_at(&mut bar, &all, at, notch_down()), vec![]);
}

#[test]
fn shift_wheel_scrolls_the_strip_and_selects_nothing() {
    let all = numbered(30);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let before = resting(&bar, 0);
    let shift_down = notches(vec2(0.0, -1.0), egui::Modifiers::SHIFT);
    let at = bar.rects[0].center();
    assert_eq!(wheel_at(&mut bar, &all, at, shift_down), vec![]);
    let after = resting(&bar, 0);
    assert!(
        after.left() < before.left() - 1.0,
        "the strip scrolled: tab 0 {before:?} to {after:?}"
    );
}

#[test]
fn a_plain_wheel_over_overflowing_wrap_rows_does_not_scroll_them() {
    let (mut bar, all) = overflowing_wrap(59);
    let before = resting(&bar, 59);
    let at = bar.rects[59].center();
    // At the last tab a notch down goes nowhere, and the rows stay.
    assert_eq!(wheel_at(&mut bar, &all, at, notch_down()), vec![]);
    assert_eq!(resting(&bar, 59), before);
    // A notch up selects the tab before it; the rows stay.
    let up = notches(vec2(0.0, 1.0), egui::Modifiers::NONE);
    assert_eq!(
        wheel_at(&mut bar, &all, at, up),
        vec![Command::SelectTab(TabId::from(58))]
    );
    assert_eq!(resting(&bar, 59), before);
}

#[test]
fn shift_wheel_scrolls_overflowing_wrap_rows() {
    let (mut bar, all) = overflowing_wrap(0);
    let before = resting(&bar, 0);
    let at = bar.rects[0].center();
    let shift_down = notches(vec2(0.0, -1.0), egui::Modifiers::SHIFT);
    assert_eq!(wheel_at(&mut bar, &all, at, shift_down), vec![]);
    let after = resting(&bar, 0);
    assert!(
        after.top() < before.top() - 1.0,
        "the first row moved up: {before:?} to {after:?}"
    );
}

/// The repo tint every [`repo_deco`] carries.
const TINT: Rgb = Rgb(200, 80, 80);

/// A tab decoration of a terminal in the repo "witty" at `/src/witty`,
/// no branch label.
fn repo_deco() -> TabDeco {
    TabDeco {
        branch: None,
        tint: Some(TINT),
        repo_name: Some("witty".to_owned()),
        repo_label: None,
        repo_path: Some("/src/witty".to_owned()),
    }
}

/// A bar of `list` in Wrap style with `decos`, marking the repo with
/// `repo_marker`, after the frames that install the fonts; the pointer is
/// off the bar.
fn marked_bar(list: &[TabView], decos: &[TabDeco], repo_marker: RepoMarker) -> Bar {
    let mut bar = Bar::new(TabStyle::Wrap, decos);
    bar.repo_marker = repo_marker;
    bar.step(list, vec![egui::Event::PointerMoved(pos2(300.0, 300.0))]);
    bar.step(list, Vec::new());
    bar
}

/// The filled circles and rects the last frame painted in `color`.
fn painted_in(bar: &Bar, color: Color32) -> (Vec<egui::epaint::CircleShape>, Vec<Rect>) {
    let mut circles = Vec::new();
    let mut rects = Vec::new();
    for cs in &bar.shapes {
        match &cs.shape {
            egui::Shape::Circle(c) if c.fill == color => circles.push(*c),
            egui::Shape::Rect(r) if r.fill == color => rects.push(r.rect),
            _ => {}
        }
    }
    (circles, rects)
}

/// Every text the last frame drew.
fn texts(bar: &Bar) -> Vec<String> {
    bar.shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

/// Rests the pointer at `at` for a second of egui's clock, long enough
/// for a tooltip to show; returns the texts of the last frame.
fn hover_at(bar: &mut Bar, list: &[TabView], at: egui::Pos2) -> Vec<String> {
    bar.step(list, vec![egui::Event::PointerMoved(at)]);
    for _ in 0..60 {
        bar.step(list, Vec::new());
    }
    texts(bar)
}

#[test]
fn every_tab_paints_a_close_button() {
    let list = tabs(&["zsh", "vim", "htop"]);
    let bar = marked_bar(&list, &[], RepoMarker::Dot);
    let crosses = bar.text_rects("×");
    assert_eq!(crosses.len(), 3, "a × on every tab: {crosses:?}");
    for (i, x) in crosses.iter().enumerate() {
        assert!(
            close_rect(bar.rects[i]).contains(x.center()),
            "tab {i}'s × sits in its close button"
        );
    }
}

#[test]
fn the_status_slot_is_reserved_without_a_status() {
    let mut list = tabs(&["zsh", "zsh"]);
    list[1].status = StatusView::NeedsYou;
    let bar = marked_bar(&list, &[], RepoMarker::Dot);
    let offset = |i: usize| bar.text_in(bar.rects[i], "zsh").left() - bar.rects[i].left();
    assert_eq!(offset(0), offset(1), "the titles start at the same offset");
    let m = marker(StatusView::NeedsYou).expect("Needs you has a marker");
    let (circles, _) = painted_in(&bar, m.color);
    assert_eq!(circles.len(), 1, "one status marker: {circles:?}");
    assert_eq!(circles[0].center, status_slot(bar.rects[1]).center());
    assert!(
        circles[0].center.x < bar.text_in(bar.rects[1], "zsh").left(),
        "the marker is left of the title"
    );
}

#[test]
fn a_click_on_the_close_button_closes_and_elsewhere_selects() {
    let list = tabs(&["zsh", "vim", "htop"]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let close = close_rect(bar.rects[1]);
    assert_eq!(
        commands(click(&mut bar, &list, close.center())),
        vec![Command::CloseTab(list[1].id)]
    );
    let title = bar.text_in(bar.rects[2], "htop").center();
    assert_eq!(
        commands(click(&mut bar, &list, title)),
        vec![Command::SelectTab(list[2].id)]
    );
}

#[test]
fn with_switching_off_the_wheel_scrolls_wrap_rows_as_before() {
    let (mut bar, all) = overflowing_wrap(0);
    bar.wheel_switches = false;
    let before = resting(&bar, 0);
    let at = bar.rects[0].center();
    assert_eq!(wheel_at(&mut bar, &all, at, notch_down()), vec![]);
    let after = resting(&bar, 0);
    assert!(
        after.top() < before.top() - 1.0,
        "the first row moved up: {before:?} to {after:?}"
    );
}

#[test]
fn no_switch_while_a_tab_is_dragged() {
    let all = five_tabs();
    let mut bar = bar_of(&all);
    let onto = bar.rects[2].center();
    let mut picked = start_drag(&mut bar, &all, 0, onto);
    picked.push(bar.step(&all, vec![notch_down()]));
    picked.push(bar.step(&all, vec![notch_down()]));
    assert_eq!(dragged(&bar), Some(TabId::from(0)), "still dragged");
    assert_eq!(commands(picked), vec![]);
}

#[test]
fn a_shift_gesture_begun_off_the_bar_switches_no_tab_on_it() {
    let all = five_tabs();
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    bar.active = 2;
    settle(&mut bar, &all);
    let touch = |phase, y: f32, modifiers| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, y),
        phase,
        source: egui::MouseWheelSource::Trackpad,
        modifiers,
    };
    let below = pos2(300.0, 300.0);
    assert!(!bar.rects.iter().any(|r| r.contains(below)), "off the bar");
    let on_bar = bar.rects[2].center();
    let mut picked = vec![
        bar.step(&all, vec![egui::Event::PointerMoved(below)]),
        // Shift held as the gesture begins over a pane.
        bar.step(
            &all,
            vec![touch(egui::TouchPhase::Start, 0.0, egui::Modifiers::SHIFT)],
        ),
        bar.step(&all, vec![egui::Event::PointerMoved(on_bar)]),
    ];
    // On the bar, Shift is let go; the swipe goes on, a notch's worth a
    // frame.
    for _ in 0..3 {
        picked.push(bar.step(
            &all,
            vec![touch(egui::TouchPhase::Move, -40.0, egui::Modifiers::NONE)],
        ));
    }
    assert_eq!(commands(picked), vec![]);
}

#[test]
fn a_touchpad_swipe_sideways_does_not_finish_a_notch() {
    let all = five_tabs();
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    bar.active = 2;
    settle(&mut bar, &all);
    let at = bar.rects[2].center();
    let point = |x: f32, y: f32| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(x, y),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    };
    let mut picked = vec![
        bar.step(&all, vec![egui::Event::PointerMoved(at)]),
        // 0.95 of a notch up.
        bar.step(&all, vec![point(0.0, 38.0)]),
        // A sideways swipe: its start is a little vertical.
        bar.step(&all, vec![point(12.0, 0.5), point(0.5, 3.0)]),
    ];
    picked.push(bar.step(&all, Vec::new()));
    assert_eq!(commands(picked), vec![]);
}

#[test]
fn a_notch_after_a_click_steps_from_the_clicked_tab() {
    let all = five_tabs();
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let up = notches(vec2(0.0, 1.0), egui::Modifiers::NONE);
    let at = bar.rects[0].center();
    // Down then back up; this bar's frames send no `Synced`, so each notch
    // steps from the latest pick while tab 0 stays active.
    let picked = vec![
        bar.step(&all, vec![egui::Event::PointerMoved(at)]),
        bar.step(&all, vec![notch_down()]),
        bar.step(&all, vec![up]),
    ];
    assert_eq!(
        commands(picked),
        vec![
            Command::SelectTab(TabId::from(1)),
            Command::SelectTab(TabId::from(0))
        ]
    );
    // The user clicks tab 1, and the view shows it active.
    let on_1 = bar.rects[1].center();
    let picked = click(&mut bar, &all, on_1);
    assert_eq!(commands(picked), vec![Command::SelectTab(TabId::from(1))]);
    bar.active = 1;
    bar.step(&all, Vec::new());
    // A notch down steps from the clicked tab.
    assert_eq!(
        bar.step(&all, vec![notch_down()]),
        Some(Command::SelectTab(TabId::from(2)))
    );
}

#[test]
fn a_notch_before_a_clicks_answer_steps_from_the_clicked_tab() {
    let all = five_tabs();
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let on_2 = bar.rects[2].center();
    let picked = click(&mut bar, &all, on_2);
    assert_eq!(commands(picked), vec![Command::SelectTab(TabId::from(2))]);
    // The server has not answered: tab 0 is still active.
    assert_eq!(
        bar.step(&all, vec![notch_down()]),
        Some(Command::SelectTab(TabId::from(3)))
    );
}

/// Whether the last frame showed all of tab `i` where it rests: none of it
/// scrolled out of sight or under the new-tab buttons.
fn wholly_shown(bar: &Bar, i: usize) -> bool {
    let (seen, rest) = (bar.rects[i], resting(bar, i));
    seen.is_positive()
        && (seen.min - rest.min).length() < 0.5
        && (seen.max - rest.max).length() < 0.5
}

/// Makes `bar`'s active tab the last wholly shown one with a hidden tab
/// after it, turns a notch down over it, then makes the pick active (as the
/// server's answer would) and settles; returns the pick's index.
fn wheel_past_the_view(bar: &mut Bar, all: &[TabView]) -> usize {
    let i = (0..all.len() - 1)
        .find(|&i| wholly_shown(bar, i) && !wholly_shown(bar, i + 1))
        .expect("a tab in view with a hidden tab after it");
    bar.active = i;
    settle(bar, all);
    let at = bar.rects[i].center();
    assert_eq!(
        wheel_at(bar, all, at, notch_down()),
        vec![Command::SelectTab(all[i + 1].id)]
    );
    assert!(!wholly_shown(bar, i + 1), "tab {} is out of view", i + 1);
    bar.active = i + 1;
    settle(bar, all);
    i + 1
}

#[test]
fn a_tab_the_wheel_selects_out_of_view_is_revealed() {
    let (mut bar, all) = overflowing_wrap(0);
    let picked = wheel_past_the_view(&mut bar, &all);
    assert!(
        wholly_shown(&bar, picked),
        "Wrap: tab {picked} {:?} rests at {:?}",
        bar.rects[picked],
        resting(&bar, picked)
    );
    let all = numbered(30);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    settle(&mut bar, &all);
    let picked = wheel_past_the_view(&mut bar, &all);
    assert!(
        shown_before_new(&bar, picked),
        "Scroll: tab {picked} {:?}",
        bar.rects[picked]
    );
}

#[test]
fn a_covered_close_button_does_not_close() {
    // Scroll style with more tabs than fit: the scrolling row ends where
    // "+ New" starts. Find a window width that cuts the last tab in view
    // through its close button.
    let all = numbered(40);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    let mut found = None;
    for w in (400_u16..700).step_by(3) {
        bar.ui.screen = vec2(f32::from(w), 400.0);
        bar.step(&all, vec![egui::Event::PointerMoved(pos2(0.0, 300.0))]);
        bar.step(&all, Vec::new());
        let cut = (0..all.len()).find(|&i| {
            let (shown, full) = (bar.rects[i], bar.cache.placed[i].rect);
            shown.is_positive() && shown.right() < full.right() - 0.5
        });
        if let Some(i) = cut {
            let close = close_rect(bar.cache.placed[i].rect);
            let edge = bar.rects[i].right();
            if close.left() + 6.0 < edge && edge < close.right() - 6.0 {
                found = Some((i, close, edge));
                break;
            }
        }
    }
    let (i, close, edge) = found.expect("a width cuts a close button in half");
    // The covered half: right of the row's end, on "+ New".
    let covered = pos2(f32::midpoint(edge, close.right()), close.center().y);
    let picked = commands(click(&mut bar, &all, covered));
    assert!(
        !picked
            .iter()
            .any(|c| matches!(c, Command::CloseTab(_) | Command::SelectTab(_))),
        "a click on tab {i}'s covered × closes and selects nothing: {picked:?}"
    );
    // The half in view still closes.
    let shown = pos2(f32::midpoint(close.left(), edge), close.center().y);
    assert_eq!(
        commands(click(&mut bar, &all, shown)),
        vec![Command::CloseTab(all[i].id)]
    );
}

#[test]
fn changing_the_repo_marker_remeasures_tabs() {
    let list = tabs(&["zsh", "vim", "htop"]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let dot = bar.cache.widths.clone();
    bar.repo_marker = RepoMarker::Underline;
    bar.step(&list, Vec::new());
    let line: Vec<f32> = dot.iter().map(|w| w - DOT_W).collect();
    assert_eq!(bar.cache.widths, line, "the underline widths");
    assert!(
        (bar.rects[0].width() - (line[0] - GAP)).abs() < 0.5,
        "the tab is drawn at its new width"
    );
}

#[test]
fn underline_mode_paints_the_tint_along_the_bottom() {
    let list = tabs(&["zsh", "vim"]);
    let decos = [repo_deco(), TabDeco::default()];
    let bar = marked_bar(&list, &decos, RepoMarker::Underline);
    let (circles, rects) = painted_in(&bar, chrome::color32(TINT));
    assert!(circles.is_empty(), "no dot: {circles:?}");
    assert_eq!(rects.len(), 1, "one underline, on the tab with a repo");
    let (line, tab) = (rects[0], bar.rects[0]);
    assert!(
        tab.contains_rect(line),
        "inside the tab: {line:?} in {tab:?}"
    );
    assert!((line.height() - 3.0).abs() < 0.01, "3 points: {line:?}");
    assert!(tab.bottom() - line.bottom() <= 1.5, "along the bottom");
    assert!(
        line.left() >= tab.left() + f32::from(RADIUS)
            && line.right() <= tab.right() - f32::from(RADIUS),
        "inset from the corners: {line:?} in {tab:?}"
    );
}

#[test]
fn dot_mode_paints_the_tint_before_the_close_button() {
    let list = tabs(&["zsh", "vim"]);
    let decos = [TabDeco::default(), repo_deco()];
    let bar = marked_bar(&list, &decos, RepoMarker::Dot);
    let (circles, rects) = painted_in(&bar, chrome::color32(TINT));
    assert!(rects.is_empty(), "no underline: {rects:?}");
    assert_eq!(circles.len(), 1, "one dot, on the tab with a repo");
    let (dot, tab) = (circles[0], bar.rects[1]);
    assert_eq!(dot.radius, TINT_D / 2.0);
    assert!(dot.center.x + dot.radius <= close_rect(tab).left());
    assert!(dot.center.x - dot.radius >= bar.text_in(tab, "vim").right());
    assert_eq!(dot.center.y, tab.center().y);
}

#[test]
fn hovering_a_marker_names_it() {
    let mut list = tabs(&["zsh"]);
    list[0].status = StatusView::NeedsYou;
    let label = marker(StatusView::NeedsYou).expect("a marker").label;
    for repo_marker in [RepoMarker::Dot, RepoMarker::Underline] {
        let mut bar = marked_bar(&list, &[repo_deco()], repo_marker);
        let tab = bar.rects[0];
        let shown = hover_at(&mut bar, &list, status_slot(tab).center());
        assert!(
            shown.iter().any(|t| t.contains(label)),
            "{repo_marker:?}: the status slot names the status: {shown:?}"
        );
        assert!(
            !shown.iter().any(|t| t.contains("witty")),
            "{repo_marker:?}: and not the repo: {shown:?}"
        );
        let shown = hover_at(&mut bar, &list, repo_marker_area(tab, repo_marker).center());
        assert!(
            shown.iter().any(|t| t.contains("witty"))
                && shown.iter().any(|t| t.contains("/src/witty")),
            "{repo_marker:?}: the repo marker names the repo and its path: {shown:?}"
        );
        assert!(
            !shown.iter().any(|t| t.contains(label)),
            "{repo_marker:?}: and not the status: {shown:?}"
        );
        assert!(
            bar.labeled("zsh, Needs you, repo witty").is_some(),
            "the accessibility label names the repo: {:?}",
            bar.labels
        );
    }
}

/// The fill and border of the pill painted exactly at `tab`.
fn pill_at(bar: &Bar, tab: Rect) -> (Color32, egui::Stroke) {
    bar.shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Rect(r) if r.rect == tab => Some((r.fill, r.stroke)),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no pill painted at {tab:?}"))
}

#[test]
fn each_tab_state_is_bordered_in_its_edge_role() {
    let list = tabs(&["zsh", "vim", "htop"]);
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let over = bar.text_in(bar.rects[1], "vim").center();
    bar.step(&list, vec![egui::Event::PointerMoved(over)]);
    bar.step(&list, Vec::new());
    let c = bar.colors;
    assert!(
        c.tab_edge != c.tab_hover_edge && c.tab_hover_edge != c.tab_active_edge,
        "the edge roles must differ for this to mean anything"
    );
    let edge = |color| egui::Stroke::new(1.0, color);
    assert_eq!(
        pill_at(&bar, bar.rects[0]),
        (c.tab_active, edge(c.tab_active_edge)),
        "active"
    );
    assert_eq!(
        pill_at(&bar, bar.rects[1]),
        (c.tab_hover, edge(c.tab_hover_edge)),
        "hovered"
    );
    assert_eq!(
        pill_at(&bar, bar.rects[2]),
        (c.tab, edge(c.tab_edge)),
        "at rest"
    );
}

/// The colour the last frame painted the text `text` inside `tab` in.
fn text_color_in(bar: &Bar, tab: Rect, text: &str) -> Color32 {
    bar.shapes
        .iter()
        .find_map(|cs| match &cs.shape {
            egui::Shape::Text(t) if t.galley.text() == text && tab.contains(t.pos) => {
                Some(t.override_text_color.unwrap_or_else(|| {
                    let own = t.galley.job.sections[0].format.color;
                    if own == Color32::PLACEHOLDER {
                        t.fallback_color
                    } else {
                        own
                    }
                }))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no text {text:?} drawn in {tab:?}"))
}

#[test]
fn the_selected_tab_draws_its_text_in_colours_guarded_on_its_fill() {
    // The title in `strong`; the branch label and the × in
    // `tab_active_text`, the chrome's `text` kept readable on the brighter
    // selected tab. A resting tab keeps `tab_text` and `text`.
    let decos: Vec<TabDeco> = (0..TITLES.len())
        .map(|_| TabDeco {
            branch: Some("main".to_owned()),
            ..repo_deco()
        })
        .collect();
    let bar = draw_bar(0, None, &decos);
    let c = bar.colors;
    let (active, rest) = (bar.rects[0], bar.rects[1]);
    assert_eq!(text_color_in(&bar, active, TITLES[0]), c.strong, "title");
    assert_eq!(
        text_color_in(&bar, active, "main"),
        c.tab_active_text,
        "branch"
    );
    assert_eq!(text_color_in(&bar, active, "×"), c.tab_active_text, "×");
    assert_eq!(
        text_color_in(&bar, rest, TITLES[1]),
        c.tab_text,
        "resting title"
    );
    assert_eq!(text_color_in(&bar, rest, "×"), c.text, "resting ×");
}

#[test]
fn a_dragged_tabs_floating_copy_paints_the_hovered_face() {
    let all = numbered(3);
    let mut bar = bar_of(&all);
    // Tab 1, not the active tab 0: the copy shows the hovered face.
    let onto = front(bar.rects[2]);
    start_drag(&mut bar, &all, 1, onto);
    let c = bar.colors;
    let fade = |color: Color32| color.gamma_multiply(drag::shapes::FLOAT_OPACITY);
    let copies: Vec<(Rect, egui::Stroke)> = bar
        .shapes
        .iter()
        .filter_map(|cs| match &cs.shape {
            egui::Shape::Rect(r) if r.fill == fade(c.tab_hover) => Some((r.rect, r.stroke)),
            _ => None,
        })
        .collect();
    assert_eq!(copies.len(), 1, "one floating copy: {copies:?}");
    let (copy, stroke) = copies[0];
    assert_eq!(stroke, egui::Stroke::new(1.0, fade(c.tab_hover_edge)));
    assert!(
        (copy.width() - (bar.cache.widths[1] - GAP)).abs() < 0.5,
        "the dragged tab's size: {copy:?}"
    );
    assert!(
        bar.text_rects("×")
            .iter()
            .any(|x| close_rect(copy).contains(x.center())),
        "the copy has its close button"
    );
}

#[test]
fn row_one_leaves_room_for_the_lead() {
    // Row one's room is the bar less the lead's: two tabs, not four.
    assert_eq!(
        tab_rows_led(&[50.0; 6], 200.0, 100.0, TabStyle::Wrap),
        vec![vec![0, 1], vec![2, 3, 4, 5]]
    );
    // A first tab wider than row one's room leaves row one to the lead.
    assert_eq!(
        tab_rows_led(&[150.0, 50.0], 200.0, 100.0, TabStyle::Wrap),
        vec![vec![], vec![0, 1]]
    );
    // So does a lone tab that fits beside the lead but not beside it and
    // the new-tab buttons at the bottom row's end.
    let (mut order, mut rows) = (Vec::new(), Vec::new());
    tab_rows_into(
        &[80.0],
        200.0,
        150.0,
        100.0,
        TabStyle::Wrap,
        &mut order,
        &mut rows,
    );
    assert_eq!(rows, vec![0..0, 0..1]);
    // Scroll style keeps one row: the lead sits outside its scrolling part.
    assert_eq!(
        tab_rows_led(&[50.0; 6], 200.0, 100.0, TabStyle::Scroll),
        vec![vec![0, 1, 2, 3, 4, 5]]
    );
}

/// A Wrap style bar of `list` in a window `width` wide (and tall enough
/// that every row is in view), with a lead `lead` points wide before row
/// one's first tab, after the frames that install the fonts.
fn led_bar(list: &[TabView], lead: f32, width: f32) -> Bar {
    let mut bar = Bar::new(TabStyle::Wrap, &[]);
    bar.ui.screen = vec2(width, 1600.0);
    bar.lead = Some(lead);
    bar.step(list, Vec::new());
    bar.step(list, Vec::new());
    bar
}

/// The width of one of [`numbered`]'s tabs, its gap included.
fn numbered_tab_width() -> f32 {
    let bar = bar_of(&numbered(1));
    bar.cache.widths[0]
}

#[test]
fn wrapped_rows_start_under_the_picker() {
    let all = numbered(16);
    let bar = led_bar(&all, 160.0, 720.0);
    let rows = bar.rows();
    assert!(rows.len() >= 3, "three rows at least: {rows:?}");
    let lead = bar.lead_rect;
    assert_eq!(lead.size(), vec2(160.0, TAB_H), "the lead is a tab high");
    let left = lead.left();
    let first = bar.rects[rows[0][0]];
    assert!(
        (first.left() - (left + 160.0 + GAP)).abs() < 0.5 && (first.top() - lead.top()).abs() < 0.5,
        "row one's first tab {first:?} starts a gap after the lead {lead:?}"
    );
    for &i in &rows[0] {
        let tab = resting(&bar, i);
        assert!(
            tab.right() <= 720.0,
            "row one's tab {i} {tab:?} runs past the bar: the lead took room"
        );
    }
    for (r, row) in rows.iter().enumerate().take(3).skip(1) {
        let tab = bar.rects[row[0]];
        assert!(
            (tab.left() - left).abs() < 0.5 && tab.top() > lead.bottom(),
            "row {r}'s first tab {tab:?} starts under the lead {lead:?}"
        );
    }
}

#[test]
fn a_narrow_bar_puts_the_first_tab_on_row_two() {
    let all = numbered(3);
    let lead = 160.0;
    let bar = led_bar(&all, lead, lead + numbered_tab_width() / 2.0);
    let rows = bar.rows();
    assert!(
        rows.len() >= 2 && rows[0].is_empty(),
        "row one holds only the lead: {rows:?}"
    );
    let mut drawn = vec![bar.lead_rect];
    drawn.extend(bar.rects.iter().copied());
    assert!(
        drawn.iter().all(Rect::is_positive),
        "the lead and every tab are drawn: {drawn:?}"
    );
    for (i, a) in drawn.iter().enumerate() {
        for b in &drawn[i + 1..] {
            assert!(!a.intersect(*b).is_positive(), "{a:?} and {b:?} overlap");
        }
    }
}

#[test]
fn a_drop_on_the_picker_lands_before_the_first_tab() {
    let all = numbered(4);
    let narrow = 160.0 + numbered_tab_width() / 2.0;
    // Row one holding tabs after the lead, and holding only the lead.
    for width in [720.0, narrow] {
        let mut bar = led_bar(&all, 160.0, width);
        let lead = bar.lead_rect;
        let at = lead.center();
        let mut picked = start_drag(&mut bar, &all, 2, at);
        let slot = bar.slot().expect("a slot is open");
        let row_one = bar.rows()[0].len();
        let start = if row_one > 0 {
            pos2(lead.right() + GAP, lead.top())
        } else {
            // The dragged tab does not fit beside the lead either.
            pos2(lead.left(), bar.rects[0].top())
        };
        assert!(
            (slot.min - start).length() < 1.5,
            "{width}: the slot {slot:?} opens at the first tab's place {start:?}"
        );
        assert!(
            !slot.intersect(lead).is_positive(),
            "{width}: the slot {slot:?} is drawn over the lead {lead:?}"
        );
        picked.extend(release(&mut bar, &all, at));
        assert_eq!(
            commands(picked),
            vec![Command::MoveTab {
                tab: all[2].id,
                to: 0
            }],
            "{width}"
        );
    }
}

#[test]
fn a_drop_beside_the_picker_on_an_empty_first_row_appends() {
    let all = tabs(&["tab 0"; 4]);
    let width = 160.0 + numbered_tab_width() / 2.0;
    let mut bar = led_bar(&all, 160.0, width);
    let picker = bar.lead_rect;
    let rows = bar.rows();
    assert!(
        rows.len() >= 2 && rows[0].is_empty(),
        "only the picker belongs on row one: {rows:?}"
    );

    // The pointer is on the bar, past the picker and beyond the next row's reach.
    let area = bar.cache.area.expect("the tab bar was drawn");
    let at = pos2(
        f32::midpoint(picker.right(), area.right()),
        picker.center().y,
    );
    assert!(picker.is_positive() && at.x > picker.right() && area.contains(at));
    assert!(bar.rects[0].top() - at.y > crate::tab_drag::ROW_REACH);

    // The dragged tab fills a row. On the last row the slot starts
    // where the last tab was and narrows just enough to clear New.
    let end = Rect::from_min_size(bar.rects[3].min, vec2(width - PINNED_W - GAP, TAB_H));
    let preview = start_drag(&mut bar, &all, 2, at);
    assert!(
        commands(preview).is_empty(),
        "the drag only previews the move"
    );
    assert_eq!(bar.lead_rect, picker, "the picker stays in place");
    let slot = bar.slot().expect("a slot is open");
    assert!(
        !slot.intersect(picker).is_positive(),
        "{slot:?} covers {picker:?}"
    );
    assert!(near(slot, end), "slot {slot:?}, expected {end:?}");
    assert_eq!(
        commands(release(&mut bar, &all, at)),
        vec![Command::MoveTab {
            tab: all[2].id,
            to: 3
        }]
    );
}

#[test]
fn scroll_style_keeps_the_picker_out_of_the_scrolling_row() {
    let all = numbered(20);
    let mut bar = Bar::new(TabStyle::Scroll, &[]);
    bar.lead = Some(160.0);
    bar.step(&all, Vec::new());
    bar.step(&all, Vec::new());
    let lead = bar.lead_rect;
    assert_eq!(lead.size(), vec2(160.0, TAB_H), "the lead is a tab high");
    let first = bar.rects[0];
    assert!(
        (first.left() - (lead.right() + GAP)).abs() < 0.5,
        "the row {first:?} starts a gap after the lead {lead:?}"
    );
    // The last tab becomes active: the row scrolls, the lead stays.
    bar.active = all.len() - 1;
    settle(&mut bar, &all);
    assert_eq!(bar.lead_rect, lead, "the lead does not scroll");
    for r in bar.rects.iter().filter(|r| r.is_positive()) {
        assert!(
            r.left() >= lead.right() + GAP - 0.5,
            "the tab {r:?} runs under the lead {lead:?}"
        );
    }
    assert!(
        bar.rects[0] == Rect::NOTHING,
        "the row scrolled: {:?}",
        bar.rects[0]
    );
}

#[test]
fn progress_uses_only_the_focused_pane_and_leaves_tab_width_and_attention_alone() {
    use witty_protocol::{ProgressView, TabContentView};
    let mut list = tabs(&["Review"]);
    let id = list[0].focused().unwrap();
    list[0].status = StatusView::NeedsYou;
    list[0].layout_mut().unwrap().nodes =
        [LayoutNode::Leaf(id), LayoutNode::Leaf(TerminalId(42))].into();
    let mut bar = marked_bar(&list, &[], RepoMarker::Dot);
    let plain = bar.rects[0];
    let title = bar.text_rect("Review").unwrap();
    bar.terminals.insert(
        id,
        TerminalView {
            id,
            progress: Some(ProgressView::Running(Some(50))),
            ..Default::default()
        },
    );
    bar.step(&list, vec![]);
    assert_eq!(bar.rects[0], plain);
    assert_eq!(bar.text_rect("Review").unwrap(), title);
    assert!(
        bar.labels
            .iter()
            .any(|(l, _)| l.contains("Needs you") && l.contains("50%"))
    );
    let fill = |bar: &Bar| {
        bar.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.fill==crate::status::colours::WORKING && (r.rect.width()-title.width()/2.).abs()<1.))
    };
    assert!(fill(&bar));
    let TabContentView::Terminals { focused, .. } = &mut list[0].content else {
        unreachable!()
    };
    *focused = TerminalId(42);
    bar.step(&list, vec![]);
    assert!(!fill(&bar));
    assert_eq!(bar.rects[0], plain);
}
