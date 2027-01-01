//! The window's chrome, drawn: [`ClientApp::chrome`] puts the menu bar, the banner and the tab bar
//! around the panes (colours and frames from `crate::chrome`): the menu bar is the window's top
//! strip, or its bottom strip below a bottom tab bar (`menus.position`); the banner is on top; the
//! tab bar at the top or the bottom (`tabs.position`). The bar's letters light while a chord
//! modifier is held alone ([`ClientApp::light_hints`]), [`ClientApp::sync_title`] titles the window
//! after its workspace, and [`ClientApp::window_opacity`] says how opaque it is.

use egui::Ui;
use witty_config::{MenuPosition, TabPosition};

use super::ClientApp;
use crate::command::Command;
use crate::menus::hints::HintFacts;
use crate::menus::mode::{ChordKeys, MenuBarMode};
use crate::menus::{MenuPick, OverviewButton, menu_bar};
use crate::tabs::{BarLead, TabBarModel, tab_bar};
use crate::workspaces::{PickerMoves, picker_name, workspace_switcher, workspace_switcher_width};

/// What the menu bar draws of menu mode while it is off.
static MENU_OFF: MenuBarMode = MenuBarMode::Off;

/// The tab strip reserves a place for this control while a pane is zoomed.
fn restore_button(ui: &Ui, rect: egui::Rect, colors: &crate::chrome::ChromeColors) -> bool {
    const LABEL: &str = "Restore Panes";
    let button = ui.interact(
        rect,
        egui::Id::unique("restore-panes"),
        egui::Sense::click(),
    );
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), LABEL));
    let fill = if button.hovered() || button.has_focus() {
        colors.picker_hover
    } else {
        colors.picker
    };
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.rect(
        rect,
        4.,
        fill,
        egui::Stroke::new(crate::chrome::EDGE_W, colors.picker_edge),
        egui::StrokeKind::Inside,
    );
    crate::kept_text::paint(
        &painter,
        rect.center(),
        egui::Align2::CENTER_CENTER,
        LABEL,
        &egui::TextStyle::Button.resolve(ui.style()),
        colors.strong,
    );
    button.clicked()
}

impl ClientApp {
    /// The menu bar, the banner and the tab bar. The menu bar's panel is
    /// drawn first, so it is the window's outermost strip on its side.
    pub(super) fn chrome(&mut self, ui: &mut Ui) {
        let mut picked: Option<Command> = None;
        let mut bar = None;
        let hints = self.light_hints();
        let menu_frame = crate::chrome::menu_frame(&self.chrome);
        let menu_panel = match self.settings.get().menus.position {
            MenuPosition::Bottom => egui::Panel::bottom("witty-menu"),
            // Top, and any position added later until it is drawn.
            _ => egui::Panel::top("witty-menu"),
        };
        menu_panel
            .frame(menu_frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                let cx = self.window_facts();
                let (mode, highlight) = self
                    .mode
                    .menu()
                    .map_or((&MENU_OFF, None), |on| (&on.mode, on.highlight));
                let overview = OverviewButton {
                    count: self.mirror.needs_you(),
                    open: self.overview.is_some(),
                    shown: cx.has_workspace,
                };
                bar = menu_bar(ui, &cx, mode, highlight, &self.chrome, overview, hints);
            });
        match bar {
            None => {}
            Some(MenuPick::Run(c)) => {
                // Picked with the mouse, from menu mode's drop-down too.
                if self.mode.menu().is_some() {
                    self.end_mode();
                }
                picked = Some(c);
            }
            Some(MenuPick::OpenSubmenu { depth, index }) => {
                if let Some(on) = self.mode.menu_mut() {
                    on.open_child(depth, index);
                }
            }
        }

        self.draw_banner(ui);
        self.broadcast_banner(ui);

        if let Some(c) = self.tab_panel(ui) {
            picked = Some(c);
        }

        if let Some(c) = picked {
            self.run(c);
        }
    }

    /// Feeds this frame's events to the hint light and returns what the
    /// badges show by. Armed and not yet lit, it asks for the frame that
    /// lights it. Only while the chords can fire ([`Self::live_chords`]: not
    /// with Witty mode off, a preedit showing, or a dialog, the search bar or
    /// select mode open) does it light. A chord modifier already held when
    /// the chords come back (Witty mode turned on with Ctrl down, a dialog
    /// closed with Alt down) lights nothing until it is pressed again.
    fn light_hints(&mut self) -> HintFacts {
        let chords = self.live_chords();
        let light = &mut self.hint_light;
        let now = self.ctx.input(|i| {
            for ev in &i.events {
                light.feed(ev, i.time, chords);
            }
            i.time
        });
        let live = chords != ChordKeys::NONE;
        if live && let Some(secs) = self.hint_light.wake_in(now) {
            self.ctx
                .request_repaint_after(std::time::Duration::from_secs_f64(secs));
        }
        HintFacts {
            witty_mode: self.witty_mode,
            hints: self.settings.get().menus.hints,
            held: live && self.hint_light.lit(now),
        }
    }

    /// Titles the window after the shown workspace (`"<name> | Witty"`),
    /// sending the title only when the name changes.
    pub(super) fn sync_title(&mut self) {
        if let Some(title) = self
            .title
            .update(self.mirror.workspace().map(|w| w.name.as_str()))
        {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
    }

    /// Keeps the title bar winit draws, where the compositor draws none, to the window's title and colours.
    pub(super) fn sync_title_bar(
        &mut self,
        window: Option<&std::sync::Arc<winit::window::Window>>,
    ) {
        if let Some(window) = window {
            let name = self.mirror.workspace().map(|w| w.name.as_str());
            self.title_bar.update(&self.ctx, window, name, &self.chrome);
        }
    }

    /// The opacity actually drawn: a window opened opaque cannot show the desktop, so it stays
    /// at 1.0 whatever the setting says.
    pub(super) fn window_opacity(&self) -> f32 {
        if self.transparent {
            self.settings.get().window.opacity
        } else {
            1.0
        }
    }

    /// The tab bar, at the top or bottom as set, with the workspace picker
    /// at the start of its first row unless hidden for a lone workspace
    /// (wrapped rows run under it). Returns the command picked, if any.
    fn tab_panel(&mut self, ui: &mut Ui) -> Option<Command> {
        // Taken out while the bar draws, so the facts can borrow the whole
        // window (moving the buffers allocates nothing).
        let (mut tab_rects, mut cache) = self.windows.lend_tab_bar();
        let picked = self.draw_tab_panel(ui, &mut cache, &mut tab_rects);
        self.windows.put_back_tab_bar(tab_rects, cache);
        picked
    }

    /// [`Self::tab_panel`]'s drawing, with the bar's buffers.
    fn draw_tab_panel(
        &mut self,
        ui: &mut Ui,
        cache: &mut crate::tabs::TabBarCache,
        tab_rects: &mut Vec<egui::Rect>,
    ) -> Option<Command> {
        let ws = self.mirror.workspace()?;
        let entries = self.workspaces.switcher.as_slice();
        let settings = self.settings.get().workspaces;
        let freeform = settings.window_mode == witty_config::WindowMode::Switcher;
        let multiple = self.workspaces.has_multiple(settings.window_mode);
        let switcher = !settings.hide_single_switcher || multiple;
        let tab_facts = |tab| self.window_facts_for_tab(tab);
        let frame = crate::chrome::bar_frame(&self.chrome);
        // The whole bar, its frame included, takes at most a third of the
        // window's height: the panes always keep some.
        let max_height = ui.ctx().content_rect().height() / 3.0 - frame.total_margin().sum().y;
        let model = TabBarModel {
            workspace: &ws.name,
            git: &self.mirror.git_labels,
            browser_path: &|id| self.git.browser_path(id),
            tabs: &ws.tabs,
            decos: self.mirror.tab_decos(),
            active: usize::try_from(ws.active_tab).unwrap_or(usize::MAX),
            style: self.settings.tab_style(),
            repo_marker: self.settings.tab_repo_marker(),
            show_agent_icons: self.settings.get().tabs.show_agent_icons,
            max_height,
            max_width: self.settings.get().tabs.max_width_px,
            wheel_switches: self.settings.get().tabs.wheel_switches,
            profiles: &self.profiles.labels,
            shortcuts: &self.new_shortcuts,
            facts: self.window_facts(),
            tab_facts: &tab_facts,
            terminals: self.mirror.statuses(),
            colors: &self.chrome,
        };
        let panel = match self.settings.tab_position() {
            TabPosition::Bottom => egui::Panel::bottom("witty-tabs"),
            // Top, and any position added later until it is drawn.
            _ => egui::Panel::top("witty-tabs"),
        };
        let bar = panel
            .frame(frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                // The panel clips to its own rect, frame included: where
                // it sits in the window says which way the picker's list
                // opens.
                let bar_rect = ui.clip_rect();
                let zoom = self.mirror.zoomed();
                let picker =
                    switcher.then(|| workspace_switcher_width(ui, picker_name(entries, &ws.name)));
                let width = zoom.map_or(picker, |_| Some(picker.unwrap_or_default() + 116.0));
                let mut chosen = None;
                let mut draw = |ui: &mut Ui, rect: egui::Rect| {
                    let mut picker_rect = rect;
                    if let Some(term) = zoom {
                        let mut restore = rect;
                        restore.set_left((rect.right() - 112.).max(rect.left()));
                        picker_rect.set_right(restore.left() - 4.);
                        if restore_button(ui, restore, &self.chrome) {
                            chosen = Some(Command::ZoomPane(term));
                            return;
                        }
                    }
                    if picker.is_none() {
                        return;
                    }
                    chosen = workspace_switcher(
                        ui,
                        picker_rect,
                        bar_rect,
                        &model.facts,
                        &ws.name,
                        &self.chrome,
                        PickerMoves {
                            here: freeform,
                            new_window: freeform && multiple,
                        },
                    );
                };
                let lead = width.map(|width| BarLead {
                    width,
                    draw: &mut draw,
                });
                let from_tabs = tab_bar(ui, &model, cache, tab_rects, lead).picked;
                chosen.or(from_tabs)
            });
        self.tab_bar_drawn(bar.response.rect);
        bar.inner
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FrameIn;
    use super::*;

    #[test]
    fn the_window_is_titled_after_its_workspace_once_per_change() {
        let title_commands = |out: &egui::FullOutput| -> Vec<String> {
            out.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter_map(|c| match c {
                    egui::ViewportCommand::Title(t) => Some(t.clone()),
                    _ => None,
                })
                .collect()
        };
        let mut app = ClientApp::for_test();
        let mut ws = witty_protocol::WorkspaceView::default();
        ws.name = witty_protocol::WireName::cut("api");
        app.show(ws);
        let area = super::super::test_support::AREA;
        let out = app.pass_in(area, 1.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), ["api | Witty"]);
        let out = app.pass_in(area, 2.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), Vec::<String>::new());
        let mut renamed = app.mirror.workspace().cloned().expect("a workspace");
        renamed.name = witty_protocol::WireName::cut("web");
        app.show(renamed);
        let out = app.pass_in(area, 3.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), ["web | Witty"]);
    }

    /// The titles one frame of `sync_title` sends to the window.
    fn titles_sent(app: &mut ClientApp, t: f64) -> Vec<String> {
        let out = app.pass_in(super::super::test_support::AREA, t, Vec::new(), |app, _| {
            app.sync_title();
        });
        out.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter_map(|c| match c {
                egui::ViewportCommand::Title(t) => Some(t.clone()),
                _ => None,
            })
            .collect()
    }

    fn named(id: u64, name: &str) -> witty_protocol::WorkspaceView {
        let mut ws = witty_protocol::WorkspaceView::default();
        ws.id = witty_protocol::WorkspaceId::from(id);
        ws.name = witty_protocol::WireName::cut(name);
        ws
    }

    #[test]
    fn title_follows_a_rename() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Witty"]);
        app.show(named(1, "web"));
        assert_eq!(titles_sent(&mut app, 2.0), ["web | Witty"]);
    }

    #[test]
    fn title_follows_a_switch() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Witty"]);
        app.show(named(2, "docs"));
        assert_eq!(titles_sent(&mut app, 2.0), ["docs | Witty"]);
    }

    #[test]
    fn title_returns_to_witty_without_a_workspace() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Witty"]);
        let _ = app.mirror.reset();
        assert_eq!(titles_sent(&mut app, 2.0), ["Witty"]);
    }

    /// A workspace of `n` tabs (ids 1 to `n`, each terminals 1 and 2 side by
    /// side), the last one active.
    fn many_tabs(n: u64) -> witty_protocol::WorkspaceView {
        use super::super::test_support::{split, term};
        let mut ws = split(witty_protocol::SplitDir::Right, term(1), term(2));
        let first = ws.tabs.remove(0);
        ws.tabs = witty_protocol::WireVec::cut(
            (1..=n)
                .map(|i| {
                    let mut tab = first.clone();
                    tab.id = witty_protocol::TabId::from(i);
                    tab.title = witty_protocol::WireChars::cut(format!("tab {i}"));
                    tab
                })
                .collect(),
        );
        ws.active_tab = u32::try_from(n - 1).unwrap();
        ws
    }

    /// One window frame in a window of `screen` at `time`. Returns the
    /// space the chrome (the menu bar, the banner and the tab bar) left the
    /// panes: the area the frame laid them out in.
    fn chrome_frame(app: &mut ClientApp, screen: egui::Rect, time: f64) -> egui::Rect {
        app.frame(FrameIn::idle().at(time).screen(screen));
        app.mirror.area()
    }

    #[test]
    fn the_bottom_menu_bar_is_the_outermost_strip() {
        use super::super::test_support::{text, window};
        use witty_config::MenuPosition;
        let screen = window(1200.0, 800.0);
        // A settled window of three tabs with the bars at `tabs` and
        // `menus`: the panes' area, where the File title is, and the tabs.
        let settled = |tabs: TabPosition, menus: MenuPosition| {
            let mut app = ClientApp::for_test();
            crate::chrome::install_fonts(&app.ctx);
            app.settings.get_mut().tabs.position = tabs;
            app.settings.get_mut().menus.position = menus;
            app.show(many_tabs(3));
            let mut out = egui::FullOutput::default();
            for t in 1..=4 {
                out = app.frame(FrameIn::idle().at(f64::from(t)).screen(screen));
            }
            let file = text(&out, "File").1;
            (app.mirror.area(), file, app.windows.tab_rects().to_vec())
        };
        let (both_top, file, _) = settled(TabPosition::Top, MenuPosition::Top);
        assert!(
            file.bottom() <= both_top.top(),
            "File {file:?} is above the panes"
        );
        for tabs in [TabPosition::Top, TabPosition::Bottom] {
            let (area, file, tab_rects) = settled(tabs, MenuPosition::Bottom);
            assert!(
                file.top() >= area.bottom(),
                "{tabs:?}: File {file:?} is below the panes {area:?}"
            );
            assert_eq!(tab_rects.len(), 3, "{tabs:?}: the tabs are drawn");
            for r in tab_rects {
                assert!(
                    file.top() >= r.bottom(),
                    "{tabs:?}: File {file:?} is below the tab {r:?}"
                );
            }
            assert!(
                (area.height() - both_top.height()).abs() <= 0.5,
                "{tabs:?}: the panes keep their height: {area:?}, {both_top:?}"
            );
        }
    }

    #[test]
    fn wrap_style_leaves_the_panes_their_height() {
        use super::super::test_support::{term, window};
        // A tall window with rows enough to fill it, and a short one.
        for (screen, n) in [(window(1200.0, 800.0), 400), (window(1200.0, 150.0), 60)] {
            let h = screen.height();
            // Where the panes start with no tab bar: below the menu bar (at
            // the top by default) and the banner (the test app has no
            // connection).
            let mut bare = ClientApp::for_test();
            crate::chrome::install_fonts(&bare.ctx);
            let above = (1..=3)
                .map(|t| chrome_frame(&mut bare, screen, f64::from(t)))
                .last()
                .unwrap()
                .top();

            let mut app = ClientApp::for_test();
            crate::chrome::install_fonts(&app.ctx);
            app.settings.choose_tab_style(witty_config::TabStyle::Wrap);
            app.show(many_tabs(n));
            let mut left = egui::Rect::NOTHING;
            // Half a second of egui's clock: any scroll's animation ends.
            for i in 0..30 {
                left = chrome_frame(&mut app, screen, 1.0 + f64::from(i) / 60.0);
            }
            let bar = left.top() - above;
            assert!(bar <= h / 3.0 + 0.5, "{h}: the bar takes {bar} of {h}");
            let (_, pane) = app.pane_rects(term(1));
            assert!(
                pane.height() > 0.0 && pane.height() >= h - above - h / 3.0 - 1.0,
                "{h}: the panes keep their height: {pane:?}"
            );
            // The active tab, on the last row, past the cap, is scrolled into view.
            let active = app.windows.tab_rects()[usize::try_from(n - 1).unwrap()];
            assert!(
                active.height() >= crate::tabs::TAB_H - 0.5
                    && active.top() >= above
                    && active.bottom() <= left.top(),
                "{h}: the active tab {active:?} is in the bar, {above} to {}",
                left.top()
            );
        }
    }

    /// A window of `n` tabs in Wrap style and window mode `mode`, `screen`
    /// big, with assistive technology on (the picker reports its rect
    /// there), after the frames that settle it. Its workspace's name is
    /// long: the picker is at its widest, wider than a tab, so row one
    /// cannot keep its tabs beside it.
    fn wrapped(n: u64, mode: witty_config::WindowMode, screen: egui::Rect) -> ClientApp {
        let mut app = ClientApp::for_test();
        crate::chrome::install_fonts(&app.ctx);
        app.ctx.enable_accesskit();
        app.settings.choose_tab_style(witty_config::TabStyle::Wrap);
        app.settings.get_mut().workspaces.window_mode = mode;
        let mut ws = many_tabs(n);
        ws.name = witty_protocol::WireName::cut("a workspace with a long name, past the cap");
        app.show(ws);
        for t in 1..=4 {
            app.frame(FrameIn::idle().at(f64::from(t)).screen(screen));
        }
        app
    }

    /// The rect of the one widget `out` named a combo box (the workspace
    /// picker), if any.
    fn picker_rect(out: &egui::FullOutput) -> Option<egui::Rect> {
        let combos: Vec<egui::Rect> = out
            .platform_output
            .accesskit_update
            .iter()
            .flat_map(|u| &u.nodes)
            .filter(|(_, n)| n.role() == egui::accesskit::Role::ComboBox)
            .filter_map(|(_, n)| n.bounds())
            .map(|b| {
                #[allow(clippy::cast_possible_truncation)] // test: points fit an f32
                egui::Rect::from_min_max(
                    egui::pos2(b.x0 as f32, b.y0 as f32),
                    egui::pos2(b.x1 as f32, b.y1 as f32),
                )
            })
            .collect();
        assert!(combos.len() <= 1, "one combo box at most: {combos:?}");
        combos.first().copied()
    }

    /// The tab bar's rows now, and the rows `tab_rows_into` gives its tabs'
    /// widths in a bar across `screen` with row one's first `inset` points
    /// taken (the bar's frame and the new-tab buttons left out as the bar
    /// leaves them out).
    fn rows_and_split(
        app: &ClientApp,
        screen: egui::Rect,
        inset: f32,
    ) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
        let cache = app.windows.tab_bar_cache();
        let frame = crate::chrome::bar_frame(&app.chrome).total_margin().sum().x;
        let available = screen.width() - frame;
        let (mut order, mut rows) = (Vec::new(), Vec::new());
        crate::tabs::tab_rows_into(
            cache.widths(),
            available,
            available - crate::new_button::PINNED_W,
            inset,
            witty_config::TabStyle::Wrap,
            &mut order,
            &mut rows,
        );
        let split = rows.iter().map(|r| order[r.clone()].to_vec()).collect();
        (cache.rows(), split)
    }

    /// At a scale where a tab's height is not whole pixels, too.
    #[test]
    fn the_new_button_follows_the_last_tab_at_every_ui_size() {
        use super::super::test_support::{text, window};
        let screen = window(1200.0, 800.0);
        let mut away = Vec::new();
        for half_px in 20..=48u8 {
            let size = f32::from(half_px) / 2.0;
            let mut app = wrapped(3, witty_config::WindowMode::Single, screen);
            app.settings.get_mut().ui_font_size_px = size;
            app.frame(FrameIn::idle().screen(screen));
            app.frame(FrameIn::idle().screen(screen));
            let out = app.frame(FrameIn::idle().screen(screen));
            assert!((app.ctx.zoom_factor() - size / 13.5).abs() < 1e-6);
            let plus = text(&out, "+").1;
            let last = app.windows.tab_rects()[2];
            if plus.left() - last.right() > crate::tabs::TAB_H {
                away.push(size);
            }
        }
        assert!(away.is_empty(), "the + left the tabs at {away:?}");
    }

    #[test]
    fn the_picker_is_a_tab_high() {
        use super::super::test_support::window;
        let screen = window(1200.0, 800.0);
        for mode in [
            witty_config::WindowMode::Switcher,
            witty_config::WindowMode::Single,
        ] {
            let mut app = wrapped(3, mode, screen);
            let out = app.frame(FrameIn::idle().at(5.0).screen(screen));
            let picker = picker_rect(&out).expect("the picker is drawn");
            let first = app.windows.tab_rects()[0];
            assert!(
                (picker.height() - crate::tabs::TAB_H).abs() < 0.5
                    && (picker.top() - first.top()).abs() < 0.5,
                "{mode:?}: the picker {picker:?} is a tab high, on the first tab's row {first:?}"
            );
            assert!(
                (first.left() - (picker.right() + crate::tabs::GAP)).abs() < 0.5,
                "{mode:?}: row one's first tab {first:?} follows the picker {picker:?}"
            );
        }
    }

    #[test]
    fn without_a_lead_the_rows_are_unchanged() {
        use super::super::test_support::window;
        let screen = window(1200.0, 800.0);
        let mut app = wrapped(30, witty_config::WindowMode::Window, screen);
        let out = app.frame(FrameIn::idle().at(4.5).screen(screen));
        assert!(
            picker_rect(&out).is_some(),
            "every mode shows the picker by default"
        );
        app.settings.get_mut().workspaces.hide_single_switcher = true;
        let out = app.frame(FrameIn::idle().at(5.0).screen(screen));
        assert_eq!(picker_rect(&out), None, "one workspace and hiding enabled");
        let (rows, split) = rows_and_split(&app, screen, 0.0);
        assert!(
            rows.len() > 1,
            "the bar must wrap for this to mean anything"
        );
        assert_eq!(rows, split, "the rows split as before the picker");
        let rects = app.windows.tab_rects();
        let (one, two) = (rects[rows[0][0]], rects[rows[1][0]]);
        assert!(
            (one.left() - two.left()).abs() < 0.5,
            "row one {one:?} starts where row two {two:?} does"
        );
    }

    #[test]
    fn the_lead_appears_and_rows_resplit() {
        use super::super::test_support::window;
        use witty_config::WindowMode;
        let screen = window(1200.0, 800.0);
        let mut app = wrapped(30, WindowMode::Window, screen);
        app.settings.get_mut().workspaces.hide_single_switcher = true;
        app.frame(FrameIn::idle().at(4.5).screen(screen));
        let (before, _) = rows_and_split(&app, screen, 0.0);
        // The next frame after the setting changes, the rows split around the picker.
        app.settings.get_mut().workspaces.hide_single_switcher = false;
        let out = app.frame(FrameIn::idle().at(5.0).screen(screen));
        let picker = picker_rect(&out).expect("the switcher is visible again");
        let tab = app.windows.tab_bar_cache().widths()[0];
        assert!(
            picker.width() + crate::tabs::GAP > tab,
            "the picker {picker:?} must be wider than a tab ({tab}) for this to mean anything"
        );
        let (after, split) = rows_and_split(&app, screen, picker.width() + crate::tabs::GAP);
        assert_eq!(after, split, "the rows split around the picker that frame");
        assert!(
            after[0].len() < before[0].len() || after.len() > before.len(),
            "row one ends earlier: {before:?} became {after:?}"
        );
        let first = app.windows.tab_rects()[after[0][0]];
        assert!(
            (first.left() - (picker.right() + crate::tabs::GAP)).abs() < 0.5,
            "row one's first tab {first:?} follows the picker {picker:?}"
        );
        // And back: the picker goes, the rows split as before, that frame.
        app.settings.get_mut().workspaces.hide_single_switcher = true;
        let out = app.frame(FrameIn::idle().at(6.0).screen(screen));
        assert_eq!(picker_rect(&out), None);
        assert_eq!(rows_and_split(&app, screen, 0.0).0, before);
    }
}
