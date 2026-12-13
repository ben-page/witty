//! A hook for the tray's bench (`benches/update.rs`): the pure part of the tray's update for a new
//! Overview, as `TrayService` runs it on `ServerMsg::Overview`, with no bus. Not part of the API.

use std::time::Instant;

use jetty_config::NotificationSettings;
use jetty_protocol::OverviewView;

use crate::dbus::item_model;
use crate::menu::{MenuState, refresh_menu};
use crate::model::TrayModel;
use crate::policy::NotifyPolicy;

/// The tray's update steps that need no bus, through the functions `TrayService` and `SniTray`
/// call: the notification policy's decision (`NotifyPolicy::on_view`), the menu refresh
/// (`refresh_menu`, the service's `refresh_tray`) and, when the model changed, the tray item's
/// model with its badged pixmaps (`item_model`, what `SniTray::set` sends). Left out: sending the
/// notifications and the item over the bus, and the settings notice (it does work only while a
/// settings error is held).
#[doc(hidden)]
#[derive(Debug)]
pub struct UpdateBench {
    policy: NotifyPolicy,
    settings: NotificationSettings,
    icons: Vec<(u32, Vec<u8>)>,
    model: Option<TrayModel>,
}

impl UpdateBench {
    /// A tray that has seen no view, with the default notification settings and `icons` (each a side
    /// in pixels and side × side RGBA pixels) as its icon.
    #[must_use]
    pub fn new(icons: Vec<(u32, Vec<u8>)>) -> Self {
        Self {
            policy: NotifyPolicy::new(),
            settings: NotificationSettings::default(),
            icons,
            model: None,
        }
    }

    /// Takes `view` at `now` as the service does; returns the notification actions decided plus the
    /// pixmap bytes built (0 when the model did not change).
    pub fn update(&mut self, view: &OverviewView, now: Instant) -> usize {
        let actions = self.policy.on_view(view, &self.settings, now);
        let state = MenuState {
            paused: self.policy.paused(now),
        };
        let (_menu_actions, changed) = refresh_menu(view, &state, &mut self.model);
        let mut built = actions.len();
        // What `SniTray::set` builds from a changed model.
        if let Some(model) = changed {
            let item = item_model(model, &self.icons);
            built += item
                .icon_pixmaps
                .iter()
                .map(|(_, p)| p.len())
                .sum::<usize>();
        }
        built
    }
}
