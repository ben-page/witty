//! The window's chrome, drawn: [`ClientApp::chrome`] puts the menu bar, the banner and the tab bar
//! around the panes (colours and frames from `crate::chrome`): the menu bar is the window's top
//! strip, or its bottom strip below a bottom tab bar (`menus.position`); the banner is on top; the
//! tab bar at the top or the bottom (`tabs.position`). The bar's letters light while a chord
//! modifier is held alone ([`ClientApp::light_hints`]), [`ClientApp::sync_title`] titles the window
//! after its workspace, and [`ClientApp::window_opacity`] says how opaque it is.

use egui::Ui;
use jetty_config::{MenuPosition, TabPosition};

use super::ClientApp;
use crate::command::Command;
use crate::menus::hints::HintFacts;
use crate::menus::mode::{ChordKeys, MenuBarMode};
use crate::menus::{MenuPick, OverviewButton, menu_bar};
use crate::tabs::{TabBarModel, tab_bar};
use crate::workspaces::workspace_switcher;

/// What the menu bar draws of menu mode while it is off.
static MENU_OFF: MenuBarMode = MenuBarMode::Off;

impl ClientApp {
    /// The menu bar, the banner and the tab bar. The menu bar's panel is
    /// drawn first, so it is the window's outermost strip on its side.
    pub(super) fn chrome(&mut self, ui: &mut Ui) {
        let mut picked: Option<Command> = None;
        let mut bar = None;
        let hints = self.light_hints();
        let menu_frame = crate::chrome::menu_frame(&self.chrome);
        let menu_panel = match self.settings.get().menus.position {
            MenuPosition::Bottom => egui::Panel::bottom("jetty-menu"),
            // Top, and any position added later until it is drawn.
            _ => egui::Panel::top("jetty-menu"),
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
    /// with Jetty mode off, a preedit showing, or a dialog, the search bar or
    /// select mode open) does it light. A chord modifier already held when
    /// the chords come back (Jetty mode turned on with Ctrl down, a dialog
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
            jetty_mode: self.jetty_mode,
            hints: self.settings.get().menus.hints,
            held: live && self.hint_light.lit(now),
        }
    }

    /// Titles the window after the shown workspace (`"<name> | Jetty"`),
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

    /// The opacity actually drawn: a window opened opaque cannot show the desktop, so it stays
    /// at 1.0 whatever the setting says.
    pub(super) fn window_opacity(&self) -> f32 {
        if self.transparent {
            self.settings.get().window.opacity
        } else {
            1.0
        }
    }

    /// The tab bar, at the top or bottom as set, with the workspace switcher
    /// left of it in switcher and single window mode (wrapped rows stay to
    /// its right). Returns the command picked, if any.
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
        &self,
        ui: &mut Ui,
        cache: &mut crate::tabs::TabBarCache,
        tab_rects: &mut Vec<egui::Rect>,
    ) -> Option<Command> {
        let ws = self.mirror.workspace()?;
        let entries = self.workspaces.switcher.as_slice();
        let switcher = self.settings.get().workspaces.window_mode.switches();
        let tab_facts = |tab| self.window_facts_for_tab(tab);
        let frame = crate::chrome::bar_frame(&self.chrome);
        // The whole bar, its frame included, takes at most a third of the
        // window's height: the panes always keep some.
        let max_height = ui.ctx().content_rect().height() / 3.0 - frame.total_margin().sum().y;
        let model = TabBarModel {
            tabs: &ws.tabs,
            decos: self.mirror.tab_decos(),
            active: usize::try_from(ws.active_tab).unwrap_or(usize::MAX),
            style: self.settings.tab_style(),
            repo_marker: self.settings.tab_repo_marker(),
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
            TabPosition::Bottom => egui::Panel::bottom("jetty-tabs"),
            // Top, and any position added later until it is drawn.
            _ => egui::Panel::top("jetty-tabs"),
        };
        let bar = panel
            .frame(frame)
            .show_separator_line(false)
            .show(ui, |ui| {
                let mut tabs = |ui: &mut Ui| tab_bar(ui, &model, cache, tab_rects).picked;
                if switcher {
                    ui.horizontal_top(|ui| {
                        let chosen = workspace_switcher(ui, entries, &ws.name, &self.chrome);
                        let from_tabs = ui.vertical(|ui| tabs(ui)).inner;
                        chosen.or(from_tabs)
                    })
                    .inner
                } else {
                    tabs(ui)
                }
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
        let mut ws = jetty_protocol::WorkspaceView::default();
        ws.name = jetty_protocol::WireName::cut("api");
        app.show(ws);
        let area = super::super::test_support::AREA;
        let out = app.pass_in(area, 1.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), ["api | Jetty"]);
        let out = app.pass_in(area, 2.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), Vec::<String>::new());
        let mut renamed = app.mirror.workspace().cloned().expect("a workspace");
        renamed.name = jetty_protocol::WireName::cut("web");
        app.show(renamed);
        let out = app.pass_in(area, 3.0, Vec::new(), |app, _| app.sync_title());
        assert_eq!(title_commands(&out), ["web | Jetty"]);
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

    fn named(id: u64, name: &str) -> jetty_protocol::WorkspaceView {
        let mut ws = jetty_protocol::WorkspaceView::default();
        ws.id = jetty_protocol::WorkspaceId::from(id);
        ws.name = jetty_protocol::WireName::cut(name);
        ws
    }

    #[test]
    fn title_follows_a_rename() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Jetty"]);
        app.show(named(1, "web"));
        assert_eq!(titles_sent(&mut app, 2.0), ["web | Jetty"]);
    }

    #[test]
    fn title_follows_a_switch() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Jetty"]);
        app.show(named(2, "docs"));
        assert_eq!(titles_sent(&mut app, 2.0), ["docs | Jetty"]);
    }

    #[test]
    fn title_returns_to_jetty_without_a_workspace() {
        let mut app = ClientApp::for_test();
        app.show(named(1, "api"));
        assert_eq!(titles_sent(&mut app, 1.0), ["api | Jetty"]);
        let _ = app.mirror.reset();
        assert_eq!(titles_sent(&mut app, 2.0), ["Jetty"]);
    }

    /// A workspace of `n` tabs (ids 1 to `n`, each terminals 1 and 2 side by
    /// side), the last one active.
    fn many_tabs(n: u64) -> jetty_protocol::WorkspaceView {
        use super::super::test_support::{split, term};
        let mut ws = split(jetty_protocol::SplitDir::Right, term(1), term(2));
        let first = ws.tabs.remove(0);
        ws.tabs = jetty_protocol::WireVec::cut(
            (1..=n)
                .map(|i| {
                    let mut tab = first.clone();
                    tab.id = jetty_protocol::TabId::from(i);
                    tab.title = jetty_protocol::WireChars::cut(format!("tab {i}"));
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
        use jetty_config::MenuPosition;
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
            app.settings.choose_tab_style(jetty_config::TabStyle::Wrap);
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
}
