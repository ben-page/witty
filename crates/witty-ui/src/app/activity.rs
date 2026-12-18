//! The activity panel beside agent terminals: the server's activity
//! messages, opening and closing panels, and drawing the active tab's open
//! panels (header, one row per command, expanded output). Each panel's rect
//! is carved from its pane in `Mirror::lay_out`, so the terminal's grid
//! (and the `Resize` it sends) already excludes it. The drawing of one panel
//! is the child `panel`; this file holds the messages, the open/close glue,
//! the pills and the loop over the open panels.
//!
//! Nothing here repaints on a timer except a visible running row, whose
//! time so far is redrawn once a second.
//!
//! The module `output` draws an expanded row's output, laid out only where
//! its own view shows it.

use std::time::Duration;

use egui::{Align2, Rect, Sense, TextStyle, Ui, vec2};
use witty_config::PanelSide;
use witty_protocol::{ServerMsg, TerminalId};

use self::panel::{panel_ui, unix_ms_now};
use super::{ClientApp, Server};
use crate::activity::{commands, commands_pill};
use crate::chrome::ChromeColors;
use crate::command::{Command, PanelItem};
use crate::galley_cache::AtlasState;
use crate::kept_text;
use crate::mirror::{Mirror, PaneRect};

mod output;
mod panel;

pub(super) use output::OutputCache;
use output::OutputInput;

/// How often a visible running row's time so far is redrawn.
const RUNNING_TICK: Duration = Duration::from_secs(1);
/// Space between the "N commands" pill and its pane's corner, in points.
const PILL_MARGIN: f32 = 8.0;
/// Space inside the "N commands" pill, in points.
const PILL_PAD: egui::Vec2 = vec2(9.0, 3.0);

/// What a click on the "N commands" pill does: its tooltip, and its name for
/// assistive technology.
const PILL_TIP: &str = "Show the agent's activity panel";

/// One frame's drawing of one panel: what its parts read, and what they
/// report.
struct PanelFrame<'a> {
    term: TerminalId,
    /// The chrome's colours: the panel's fill, its rows' fills and text.
    colors: &'a ChromeColors,
    /// Wall-clock milliseconds since the Unix epoch, for running rows.
    now: u64,
    /// The shown scratch terminal's rect, drawn over the panel.
    covered: Option<Rect>,
    /// The expanded outputs' layouts and selections.
    outputs: &'a mut OutputCache,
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
            requests.for_each(|m| {
                c.send(m);
            });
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
            let clicked = egui::Area::new(pill_id(term))
                .order(egui::Order::Middle)
                .pivot(pivot)
                .fixed_pos(at)
                .show(ui.ctx(), |ui| {
                    commands_pill_ui(ui, n, &self.chrome).clicked()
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
        let atlas = || AtlasState::of(ui.ctx());
        // A dialog's, the Overview's or menu mode's press and Escape (a
        // recording shortcut's, say) are not a selection's: the
        // panels draw before what covers them takes its input (#579). Nor is
        // a key that ended the cover in this frame's key pass (Escape closing
        // the Overview): the panes covered at the frame's start count too.
        let covered_now = super::pointer::covers_panes(self.input_owner());
        let covered = self.activity_outputs.take_covered_at_start() || covered_now;
        let input = if covered {
            OutputInput::Covered
        } else {
            OutputInput::Open {
                pressed_panes: self.pressed_panes(ui.layer_id(), ui.max_rect()),
                escape: self.activity_outputs.take_pane_escape(),
            }
        };
        let outputs = &mut self.activity_outputs;
        outputs.begin_frame(atlas, input);
        if self.mirror.panels().is_empty() {
            outputs.end_frame(atlas);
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
                colors: &self.chrome,
                now,
                covered,
                outputs: &mut self.activity_outputs,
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
        self.activity_outputs.end_frame(|| AtlasState::of(ui.ctx()));
        if ticking {
            self.ctx.request_repaint_after(RUNNING_TICK);
        }
        picked
    }
}

/// The id of `term`'s "N commands" pill (an egui `Area`).
pub(super) fn pill_id(term: TerminalId) -> egui::Id {
    egui::Id::unique(("witty-activity-pill", term.0))
}

/// The "N commands" pill for `count` commands: a quiet `pill` fill, one step
/// brighter (`pill_hover`) under the pointer. Its text is a kept text, built
/// only when the count changes. Returns its response.
fn commands_pill_ui(ui: &mut Ui, count: usize, colors: &ChromeColors) -> egui::Response {
    let font = TextStyle::Button.resolve(ui.style());
    let key = ("commands pill", count);
    let galley = kept_text::keyed(ui.ctx(), key, &font, || commands_pill(count));
    let size = galley.size() + PILL_PAD * 2.0;
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        colors.pill_hover
    } else {
        colors.pill
    };
    ui.painter().rect_filled(rect, size.y / 2.0, fill);
    ui.painter()
        .galley(rect.min + PILL_PAD, galley, colors.tab_text);
    // What `on_hover_text` does, but for its copy of the text in every frame.
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_label(PILL_TIP);
        node.set_description(PILL_TIP);
    });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_ui(|ui| {
            ui.set_max_width(ui.spacing().tooltip_width);
            ui.label(PILL_TIP);
        })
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

#[cfg(test)]
mod tests {
    use super::super::activity_tests::agent_beside_a_shell;
    use super::super::test_support::{FrameIn, button_in, text};
    use super::*;
    use crate::panes::{MIN_GRID_COLS, min_grid_width, pane_grid_rect, panel_split};
    use crate::test_events::primary;
    use egui::pos2;
    use witty_protocol::{ActivityEntryView, ClientMsg, EntryStateView, WireText, WireVec};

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
        let panel = app.panel_rect(TerminalId::from(1));
        let at = button_in(&app.frame(FrameIn::idle()), "×", panel).center();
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
                        let px = witty_core::Rect {
                            x: 0.0,
                            y: 0.0,
                            w: grid.width() * ppp,
                            h: grid.height() * ppp,
                        };
                        let (cols, _) = witty_core::grid_dims(px, cell_w, 20.0);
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
