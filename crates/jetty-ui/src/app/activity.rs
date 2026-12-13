//! The activity panel beside agent terminals: the server's activity
//! messages, opening and closing panels, and drawing the active tab's open
//! panels (header, one row per command, expanded output). Each panel's rect
//! is carved from its pane in `Mirror::lay_out`, so the terminal's grid
//! (and the `Resize` it sends) already excludes it.
//!
//! Nothing here repaints on a timer except a visible running row, whose
//! time so far is redrawn once a second.
//!
//! The module `rows_tests` tests that the rows, laid out only where the
//! panel's view shows them, draw as the whole list does.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Align, Align2, CornerRadius, FontId, Frame, Galley, Label, Layout, Margin, Rect, RichText,
    Role, ScrollArea, Sense, Stroke, TextStyle, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use jetty_config::PanelSide;
use jetty_protocol::{EntryStateView, ServerMsg, TerminalId};

use super::galley_cache::{AtlasState, LayoutCache, LayoutKey};
use super::{ClientApp, Server};
use crate::activity::{
    ActivityPanel, OutputView, RowView, commands, commands_pill, row_text, running_duration,
};
use crate::chrome::ChromeColors;
use crate::command::{Command, PanelItem};
use crate::mirror::{Mirror, PaneRect};
use crate::status::colours;

/// The panel's header.
const HEADER: &str = "Agent activity";
/// Most height of an expanded entry's output, in points.
const OUTPUT_MAX_H: f32 = 300.0;
/// How often a visible running row's time so far is redrawn.
const RUNNING_TICK: Duration = Duration::from_secs(1);
/// Padding inside the panel, in points.
const PAD: f32 = 6.0;
/// Width of a row's mark column, in points.
const MARK_W: f32 = 18.0;
/// Space between a row's command and its duration, in points.
const GAP: f32 = 8.0;
/// Space between the "N commands" pill and its pane's corner, in points.
const PILL_MARGIN: f32 = 8.0;
/// Space inside the "N commands" pill, in points.
const PILL_PAD: egui::Vec2 = vec2(9.0, 3.0);

/// One frame's drawing of one panel: what its parts read, and what they
/// report.
struct PanelFrame<'a> {
    term: TerminalId,
    /// Wall-clock milliseconds since the Unix epoch, for running rows.
    now: u64,
    /// The shown scratch terminal's rect, drawn over the panel.
    covered: Option<Rect>,
    galleys: &'a mut LayoutCache<Arc<Galley>>,
    out: PanelOutcome,
}

/// What drawing one panel asked for.
#[derive(Default)]
struct PanelOutcome {
    /// The entry whose row was clicked.
    toggle: Option<u64>,
    /// The header's close button was clicked.
    close: bool,
    /// A running row is on screen.
    running_visible: bool,
}

impl ClientApp {
    /// An `Activity` or `ActivityOutput` for `term`: applied to its panel
    /// (created on first use), sending any output requests it queues. A
    /// message that opens or closes the panel by default (its first entry,
    /// or a reset to none) lays the panes out again.
    pub(super) fn activity_message(&mut self, term: TerminalId, msg: &ServerMsg) {
        let was_open = self.activity_panel_open(term);
        let panel = self.mirror.activity_panel_entry(term);
        panel.apply(msg);
        let requests = panel.take_requests();
        if let Server::Live(c) = &self.server {
            requests.for_each(|m| c.send(m));
        } else {
            requests.for_each(drop);
        }
        if self.activity_panel_open(term) != was_open {
            self.mirror.invalidate_layout();
        }
    }

    /// Whether `term`'s activity panel is open in this window.
    pub(super) fn activity_panel_open(&self, term: TerminalId) -> bool {
        self.mirror
            .activity_panel_open(term, self.settings.get().activity_panel.open_for_agents)
    }

    /// `term`'s activity panel as its menu items show it: open, and whether
    /// its pane in the active tab is too narrow to show it.
    pub(super) fn activity_panel_item(&self, term: TerminalId) -> PanelItem {
        panel_item(term, self.activity_panel_open(term), &self.mirror)
    }

    /// Opens or closes `term`'s activity panel. For a terminal with an
    /// agent that is the choice for every agent terminal: set here and saved
    /// to `activity_panel.open_for_agents`, so every window and a reattach
    /// follow it. The scratch terminal has none.
    pub(super) fn toggle_activity_panel(&mut self, term: TerminalId) {
        let chosen = self
            .mirror
            .toggle_activity_panel(term, self.settings.get().activity_panel.open_for_agents);
        if let Some(open) = chosen {
            self.settings.set_panel_open_for_agents(open);
        }
    }

    /// Draws an "N commands" pill at the top of each active-tab pane whose
    /// terminal has an agent, at least one command and its panel closed, in
    /// the corner on the panel's side; a click opens the panel (the
    /// discoverable way in, since the panel no longer opens by itself). None
    /// while the Overview is open, under the shown scratch terminal, or on a
    /// pane showing the search bar. Returns the command a click picked.
    pub(super) fn draw_activity_pills(&self, ui: &Ui) -> Option<Command> {
        if self.overview.is_some() {
            return None;
        }
        let side = self.settings.get().activity_panel.side;
        let searching = self.mode.search().map(|b| b.term);
        let mut picked = None;
        for &PaneRect { term, outer, .. } in self.mirror.tab_panes() {
            let n = commands(term, self.mirror.activity_panels());
            let agent = self
                .mirror
                .statuses()
                .get(&term)
                .is_some_and(|v| v.agent.is_some());
            if n == 0 || !agent || searching == Some(term) || self.activity_panel_open(term) {
                continue;
            }
            let (pivot, at) = match side {
                PanelSide::Left => (
                    Align2::LEFT_TOP,
                    outer.left_top() + vec2(PILL_MARGIN, PILL_MARGIN),
                ),
                _ => (
                    Align2::RIGHT_TOP,
                    outer.right_top() + vec2(-PILL_MARGIN, PILL_MARGIN),
                ),
            };
            if self.mirror.scratch_rect().is_some_and(|r| r.contains(at)) {
                continue;
            }
            let text = commands_pill(n);
            let clicked = egui::Area::new(pill_id(term))
                .order(egui::Order::Middle)
                .pivot(pivot)
                .fixed_pos(at)
                .show(ui.ctx(), |ui| {
                    commands_pill_ui(ui, &text, &self.chrome).clicked()
                })
                .inner;
            if clicked {
                picked = Some(Command::ToggleActivityPanel(term));
            }
        }
        picked
    }

    /// Draws the active tab's open panels. Returns a command (a panel's
    /// close button); sends output requests for rows expanded this frame.
    pub(super) fn draw_activity_panels(&mut self, ui: &mut Ui) -> Option<Command> {
        let atlas = || AtlasState::of(ui);
        let galleys = &mut self.activity_galleys;
        galleys.begin_frame(atlas);
        if self.mirror.panels().is_empty() {
            galleys.end_frame(atlas);
            return None;
        }
        let now = unix_ms_now();
        let side = self.settings.get().activity_panel.side;
        let covered = self.mirror.scratch_rect();
        let mut picked = None;
        let mut ticking = false;
        for i in 0..self.mirror.panels().len() {
            let (term, rect) = self.mirror.panels()[i];
            let panel = self.mirror.activity_panels().get(&term);
            let mut frame = PanelFrame {
                term,
                now,
                covered,
                galleys: &mut self.activity_galleys,
                out: PanelOutcome::default(),
            };
            panel_ui(ui, rect, side, panel, &mut frame);
            let out = frame.out;
            ticking |= out.running_visible;
            if out.close {
                picked = Some(Command::ToggleActivityPanel(term));
            }
            if let Some(id) = out.toggle
                && let Some(msg) = self
                    .mirror
                    .activity_panel_mut(term)
                    .and_then(|p| p.toggle(id))
            {
                self.send(msg);
            }
        }
        self.activity_galleys.end_frame(|| AtlasState::of(ui));
        if ticking {
            self.ctx.request_repaint_after(RUNNING_TICK);
        }
        picked
    }
}

/// The id of `term`'s "N commands" pill (an egui `Area`).
pub(super) fn pill_id(term: TerminalId) -> egui::Id {
    egui::Id::unique(("jetty-activity-pill", term.0))
}

/// The "N commands" pill: a quiet pill like an unselected tab, one step
/// brighter under the pointer. Returns its response.
fn commands_pill_ui(ui: &mut Ui, text: &str, colors: &ChromeColors) -> egui::Response {
    let font = TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, colors.tab_text);
    let size = galley.size() + PILL_PAD * 2.0;
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        colors.tab_hover
    } else {
        colors.tab
    };
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    ui.painter()
        .galley(rect.min + PILL_PAD, galley, colors.tab_text);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text("Show the agent's activity panel")
}

/// A panel's menu item: `open`, and too narrow when its pane is in the
/// active tab (as `mirror` laid it out) but no panel was laid out for it.
pub(super) fn panel_item(term: TerminalId, open: bool, mirror: &Mirror) -> PanelItem {
    let in_tab = mirror.tab_panes().iter().any(|p| p.term == term);
    let shown = mirror.panels().iter().any(|(t, _)| *t == term);
    PanelItem {
        open,
        too_narrow: open && in_tab && !shown,
    }
}

/// Milliseconds since the Unix epoch (0 if the clock is before it).
fn unix_ms_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// One panel in `rect`, its border on the terminal's side.
fn panel_ui(
    ui: &mut Ui,
    rect: Rect,
    side: PanelSide,
    panel: Option<&ActivityPanel>,
    f: &mut PanelFrame<'_>,
) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, ui.visuals().panel_fill);
    let edge = if side == PanelSide::Left {
        rect.right() - 0.5
    } else {
        rect.left() + 0.5
    };
    let line = ui.visuals().widgets.noninteractive.bg_stroke.color;
    painter.vline(edge, rect.y_range(), Stroke::new(1.0, line));

    let inner = rect.shrink(PAD);
    let mut ui = ui.new_child(
        UiBuilder::new()
            .id_salt(("jetty-activity", f.term.0))
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
    );
    ui.set_clip_rect(inner.intersect(ui.clip_rect()));
    ui.horizontal(|ui| {
        ui.strong(HEADER);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .small_button("×")
                .on_hover_text("Hide the activity panel")
                .clicked()
            {
                f.out.close = true;
            }
        });
    });
    ui.separator();
    match panel {
        Some(p) if p.entries().len() > 0 => rows_ui(&mut ui, p, f),
        _ => {
            ui.weak("No commands yet.");
        }
    }
}

/// The rows, newest at the bottom, following new rows unless the user has
/// scrolled up. Only the rows the view shows are laid out, and every
/// expanded row with its output (its height is known only by drawing it,
/// and its cached layout is kept only while drawn); a run of collapsed rows
/// out of view is bare space of its height, so the content height, the
/// scroll bar and sticking to the bottom are the whole list's.
fn rows_ui(ui: &mut Ui, panel: &ActivityPanel, f: &mut PanelFrame<'_>) {
    let body = TextStyle::Body.resolve(ui.style());
    let mono = TextStyle::Monospace.resolve(ui.style());
    let row_h = ui
        .text_style_height(&TextStyle::Body)
        .max(ui.text_style_height(&TextStyle::Monospace))
        + 6.0;
    ScrollArea::vertical()
        .id_salt(("jetty-activity-rows", f.term.0))
        .auto_shrink(false)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let clip = ui.clip_rect();
            let mut top = ui.cursor().top();
            // The collapsed rows out of view since the last row laid out.
            let (mut skipped, mut skipped_h) = (0, 0.0);
            for row in panel.rows() {
                // egui draws a row whose edge only touches the clip rect.
                let in_view = top <= clip.bottom() && top + row_h >= clip.top();
                if !row.expanded && !in_view {
                    skipped += 1;
                    skipped_h += row_h;
                    top += row_h;
                    continue;
                }
                if skipped > 0 {
                    ui.add_space(skipped_h);
                    // The same ids for a row however far it is scrolled.
                    ui.skip_ahead_auto_ids(skipped);
                    (skipped, skipped_h) = (0, 0.0);
                }
                let fonts = (&body, &mono);
                if row_ui(ui, row, row_h, fonts, f) {
                    f.out.toggle = Some(row.entry.id);
                }
                if row.expanded {
                    output_ui(ui, row, &mono, f);
                }
                top = ui.cursor().top();
            }
            if skipped > 0 {
                ui.add_space(skipped_h);
            }
        });
}

/// One row; returns whether it was clicked.
fn row_ui(
    ui: &mut Ui,
    row: RowView<'_>,
    row_h: f32,
    (body, mono): (&FontId, &FontId),
    f: &mut PanelFrame<'_>,
) -> bool {
    let (now, covered) = (f.now, f.covered);
    let width = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
    if ui.is_rect_visible(r) {
        let e = row.entry;
        if e.state == EntryStateView::Running && covered.is_none_or(|c| !c.contains_rect(r)) {
            f.out.running_visible = true;
        }
        let visuals = ui.visuals();
        let painter = ui.painter();
        if resp.hovered() {
            painter.rect_filled(
                r,
                CornerRadius::same(2),
                visuals.widgets.hovered.weak_bg_fill,
            );
        } else if row.expanded {
            painter.rect_filled(r, CornerRadius::same(2), visuals.faint_bg_color);
        }
        let mid = r.center().y;
        let mark_at = pos2(r.left() + MARK_W / 2.0 - 1.0, mid);
        paint_mark(painter, mark_at, body.size * 0.7, e.state);
        let weak = visuals.weak_text_color();
        // Only a running row's text is formatted per frame.
        let duration = if e.state == EntryStateView::Running {
            running_duration(e, now)
        } else {
            row.duration.to_owned()
        };
        let duration = painter.layout_no_wrap(duration, body.clone(), weak);
        let dur_x = r.right() - 2.0 - duration.size().x;
        let cmd_x = r.left() + MARK_W;
        let mut job = LayoutJob::simple_singleline(
            row.command.to_owned(),
            mono.clone(),
            visuals.text_color(),
        );
        job.wrap = TextWrapping::truncate_at_width((dur_x - GAP - cmd_x).max(0.0));
        let command = painter.layout_job(job);
        let cmd_y = mid - command.size().y / 2.0;
        painter.galley(pos2(cmd_x, cmd_y), command, visuals.text_color());
        let dur_y = mid - duration.size().y / 2.0;
        painter.galley(pos2(dur_x, dur_y), duration, weak);
    }
    let clicked = resp.clicked();
    // Built only when an accessibility tree is being produced.
    resp.widget_info(|| {
        let t = row_text(row.entry, now);
        let label = format!("{} {} {}", t.mark, t.command, t.duration);
        WidgetInfo::labeled(Role::Button, true, label)
    });
    // Built only while hovered: the whole command and how it ended.
    resp.on_hover_ui(|ui| {
        ui.label(RichText::new(row.entry.command.as_str()).monospace());
        if let EntryStateView::Failed { exit: Some(code) } = row.entry.state {
            ui.label(format!("Exit status {code}"));
        }
    });
    clicked
}

/// An expanded row's output: selectable monospace text in its own scroll
/// area, at most [`OUTPUT_MAX_H`] high, laid out once into a galley.
fn output_ui(ui: &mut Ui, row: RowView<'_>, mono: &FontId, f: &mut PanelFrame<'_>) {
    let term = f.term;
    Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(Margin::same(4))
        .corner_radius(CornerRadius::same(2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(output) = row.output else {
                ui.weak("Loading…");
                return;
            };
            ScrollArea::vertical()
                .id_salt(("jetty-activity-output", term.0, row.entry.id))
                .max_height(OUTPUT_MAX_H)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if output.text.is_empty() {
                        ui.weak("No output.");
                    } else {
                        let galley = output_galley(ui, term, row.entry.id, output, mono, f.galleys);
                        ui.add(Label::new(galley).selectable(true));
                    }
                });
            if output.truncated {
                ui.weak("Output cut short.");
            }
        });
    ui.add_space(2.0);
}

/// Entry `id`'s output laid out for this frame's width, scale, font and
/// text color: the cached galley unless one of those (or the answer)
/// changed.
fn output_galley(
    ui: &Ui,
    term: TerminalId,
    id: u64,
    output: OutputView<'_>,
    mono: &FontId,
    galleys: &mut LayoutCache<Arc<Galley>>,
) -> Arc<Galley> {
    let key = LayoutKey {
        fetch: output.fetch,
        wrap_width: ui.available_width(),
        ppp: ui.pixels_per_point(),
        font: mono.clone(),
        color: ui.visuals().text_color(),
    };
    let (width, color) = (key.wrap_width, key.color);
    let galley = galleys.get_or_layout((term, id), key, || {
        ui.painter()
            .layout(output.text.to_owned(), mono.clone(), color, width)
    });
    Arc::clone(galley)
}

/// Paints a row's mark, `size` points across, centred on `c`: ✓ passed,
/// ✗ failed, ■ interrupted, ⋯ running ([`row_text`]'s marks), in the tab
/// markers' colors (Done, Failed, Gone quiet, Working). Painted rather than
/// drawn as text: egui's bundled fonts have no ✓ or ✗.
fn paint_mark(painter: &egui::Painter, c: egui::Pos2, size: f32, state: EntryStateView) {
    let h = size / 2.0;
    let at = |x: f32, y: f32| pos2(c.x + x * h, c.y + y * h);
    match state {
        EntryStateView::Passed => {
            let stroke = Stroke::new(1.6, colours::DONE);
            painter.line_segment([at(-0.9, 0.0), at(-0.3, 0.7)], stroke);
            painter.line_segment([at(-0.3, 0.7), at(0.9, -0.7)], stroke);
        }
        EntryStateView::Failed { .. } => {
            let stroke = Stroke::new(1.6, colours::FAILED);
            painter.line_segment([at(-0.7, -0.7), at(0.7, 0.7)], stroke);
            painter.line_segment([at(-0.7, 0.7), at(0.7, -0.7)], stroke);
        }
        EntryStateView::Interrupted => {
            let square = Rect::from_center_size(c, vec2(1.2 * h, 1.2 * h));
            let fill = colours::GONE_QUIET;
            painter.rect_filled(square, CornerRadius::ZERO, fill);
        }
        EntryStateView::Running => {
            let fill = colours::WORKING;
            for x in [-0.75, 0.0, 0.75] {
                painter.circle_filled(at(x, 0.0), 0.18 * size, fill);
            }
        }
    }
}

#[cfg(test)]
mod rows_tests;

#[cfg(test)]
mod tests {
    use super::super::activity_tests::agent_beside_a_shell;
    use super::super::test_support::{FrameIn, button, text};
    use super::*;
    use crate::panes::{MIN_GRID_COLS, min_grid_width, pane_grid_rect, panel_split};
    use crate::test_events::primary;
    use jetty_protocol::{ActivityEntryView, ClientMsg, WireText, WireVec};

    /// An agent (terminal 1) with `commands` passed commands and its panel open and drawn.
    fn open_agent(commands: u64) -> ClientApp {
        let mut app = agent_beside_a_shell(commands);
        app.open_panel(TerminalId::from(1));
        app.frame(FrameIn::idle());
        app.frame(FrameIn::idle());
        app.take_sent();
        app
    }

    /// A press at `at` in one frame, its release in the next: an egui click.
    fn click(app: &mut ClientApp, at: egui::Pos2) -> egui::FullOutput {
        app.frame(vec![egui::Event::PointerMoved(at), primary(at, true)]);
        app.frame(FrameIn::new(vec![primary(at, false)]).after(0.1))
    }

    /// Where the row of `command` is on screen.
    fn row_at(app: &mut ClientApp, command: &str) -> egui::Pos2 {
        text(&app.frame(FrameIn::idle()), command).1.center()
    }

    fn output_msg(entry: u64, output: &str, truncated: bool) -> ServerMsg {
        ServerMsg::ActivityOutput {
            term: TerminalId::from(1),
            entry,
            text: WireText::cut(output),
            truncated,
        }
    }

    #[test]
    fn a_row_click_expands_its_output() {
        let mut app = open_agent(2);
        let at = row_at(&mut app, "cargo test 1");
        click(&mut app, at);
        assert_eq!(
            app.take_sent(),
            [ClientMsg::ActivityOutput {
                term: TerminalId::from(1),
                entry: 1
            }]
        );
        let loading = app.frame(FrameIn::idle());
        text(&loading, "Loading…");
        app.deliver(output_msg(1, "ok: 3 passed", false));
        let shown = app.frame(FrameIn::idle());
        text(&shown, "ok: 3 passed");
        // A second click collapses it, asking for nothing.
        let at = row_at(&mut app, "cargo test 1");
        click(&mut app, at);
        assert_eq!(app.take_sent(), Vec::<ClientMsg>::new());
        let out = app.frame(FrameIn::idle());
        assert!(
            !super::super::test_support::shapes(&out)
                .iter()
                .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "ok: 3 passed"))
        );
    }

    #[test]
    fn a_click_on_a_row_scrolled_out_of_view_toggles_nothing() {
        const BELOW_HEADER: f32 = 80.0;
        // Far more rows than the panel shows: the oldest are scrolled off.
        let mut app = open_agent(100);
        let out = app.frame(FrameIn::idle());
        let shapes = super::super::test_support::shapes(&out);
        let drawn = |n: u64| {
            let want = format!("cargo test {n}");
            shapes
                .iter()
                .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == want))
        };
        assert!(drawn(100), "the newest row is in view");
        assert!(!drawn(1), "the oldest row is scrolled out");
        // Near the panel's top, where the oldest row would be if it were not
        // scrolled off: the click lands on a row that is in view, never on row 1.
        let panel = app.panel_rect(TerminalId::from(1));
        click(&mut app, panel.center_top() + egui::vec2(0.0, BELOW_HEADER));
        let asked: Vec<_> = app.take_sent();
        assert!(
            matches!(
                asked.as_slice(),
                [ClientMsg::ActivityOutput { entry, .. }] if drawn(*entry)
            ),
            "one row in view opened, not row 1: {asked:?}"
        );
        assert!(!app.mirror.activity_panels()[&TerminalId::from(1)].is_expanded(1));
    }

    #[test]
    fn the_close_button_closes_the_panel() {
        let mut app = open_agent(1);
        assert!(app.activity_panel_open(TerminalId::from(1)));
        let at = button(&app.frame(FrameIn::idle()), "×").center();
        click(&mut app, at);
        assert!(!app.activity_panel_open(TerminalId::from(1)));
        app.relayout();
        assert_eq!(app.mirror.panels().len(), 0);
    }

    #[test]
    fn a_running_entry_ticks_once_a_second() {
        let mut app = open_agent(1);
        let delay = |app: &mut ClientApp| {
            app.frame(FrameIn::idle()).viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        assert_eq!(delay(&mut app), Duration::MAX, "nothing running: no tick");
        let mut running = ActivityEntryView::default();
        running.id = 2;
        running.command = WireText::cut("sleep 9");
        running.state = EntryStateView::Running;
        app.activity_message(
            TerminalId::from(1),
            &ServerMsg::Activity {
                term: TerminalId::from(1),
                reset: false,
                entries: WireVec::cut(vec![running]),
            },
        );
        assert_eq!(delay(&mut app), RUNNING_TICK, "a running row ticks");
        assert_eq!(delay(&mut app), RUNNING_TICK, "and keeps ticking");
    }

    #[test]
    fn loading_and_cut_short_are_shown() {
        let mut app = open_agent(2);
        let at = row_at(&mut app, "cargo test 1");
        click(&mut app, at);
        text(&app.frame(FrameIn::idle()), "Loading…");
        app.deliver(output_msg(1, "partial", true));
        let out = app.frame(FrameIn::idle());
        text(&out, "partial");
        text(&out, "Output cut short.");
        // An answer that is whole shows no such line.
        let at = row_at(&mut app, "cargo test 2");
        click(&mut app, at);
        app.deliver(output_msg(2, "whole", false));
        let out = app.frame(FrameIn::idle());
        text(&out, "whole");
        let cut_short = super::super::test_support::shapes(&out)
            .iter()
            .filter(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "Output cut short."))
            .count();
        assert_eq!(cut_short, 1, "only the cut one says so");
    }

    #[test]
    fn min_grid_keeps_twenty_columns() {
        for ppp in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for cell_w in [7.0_f32, 8.4, 9.6, 17.0] {
                for x in [0.0, 0.3, 100.37, 513.9] {
                    let min_grid = min_grid_width(cell_w, ppp);
                    // The narrowest pane that keeps a panel (0.01 pt for
                    // the float error of `(x + w) - x`).
                    let w = 360.0 + min_grid + 0.01;
                    let pane = Rect::from_min_size(pos2(x, 10.0), vec2(w, 300.0));
                    for side in [PanelSide::Left, PanelSide::Right] {
                        let (term, panel) = panel_split(pane, side, 360.0, min_grid);
                        assert!(panel.is_some());
                        let grid = pane_grid_rect(term, ppp);
                        let px = jetty_core::Rect {
                            x: 0.0,
                            y: 0.0,
                            w: grid.width() * ppp,
                            h: grid.height() * ppp,
                        };
                        let (cols, _) = jetty_core::grid_dims(px, cell_w, 20.0);
                        assert!(
                            f32::from(cols) >= MIN_GRID_COLS,
                            "ppp {ppp}, cell {cell_w}, x {x}, {side:?}: {cols} columns"
                        );
                    }
                }
            }
        }
    }
}
