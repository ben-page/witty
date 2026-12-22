//! Optional desktop appearance monitor. The client starts it for profiles
//! that select a light and a dark palette. Dropping the last handle stops it.
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

const PENDING: u8 = 3;

/// A completed desktop settings read, including the fallback when the
/// desktop has no preference or the portal is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopPreference {
    /// Light when true, dark when false, or no preference.
    pub light: Option<bool>,
}

/// The desktop's latest color scheme preference. Reading it never waits
/// for the session bus. The server remains independent of desktop services.
pub struct DesktopAppearance {
    latest: Arc<AtomicU8>,
    _keep: crossbeam_channel::Sender<()>,
}

impl DesktopAppearance {
    /// Start following the portal. Call `wake` when the preference changes.
    /// With no portal the terminal keeps the configured default.
    pub fn watch(wake: impl Fn() + Send + 'static) -> Self {
        let latest = Arc::new(AtomicU8::new(PENDING));
        let (keep, stop) = crossbeam_channel::bounded(0);
        #[cfg(all(target_os = "linux", feature = "desktop-settings"))]
        {
            let value = Arc::clone(&latest);
            if std::thread::Builder::new()
                .name("witty-appearance".into())
                .spawn(move || {
                    crate::desktop::watch_appearance(&stop, |light| {
                        let next = match light {
                            Some(false) => 1,
                            Some(true) => 2,
                            None => 0,
                        };
                        if value.swap(next, Ordering::Relaxed) != next {
                            wake();
                        }
                    });
                })
                .is_err()
            {
                latest.store(0, Ordering::Relaxed);
            }
        }
        #[cfg(not(all(target_os = "linux", feature = "desktop-settings")))]
        {
            drop((stop, wake));
            latest.store(0, Ordering::Relaxed);
        }
        Self {
            latest,
            _keep: keep,
        }
    }

    /// No sample while the initial portal read is pending. A sample
    /// holds true for light, false for dark or no preference.
    pub fn sample(&self) -> Option<DesktopPreference> {
        let light = match self.latest.load(Ordering::Relaxed) {
            1 => Some(false),
            2 => Some(true),
            PENDING => return None,
            _ => None,
        };
        Some(DesktopPreference { light })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attaching_a_window_waits_for_its_first_desktop_sample() {
        let (keep, _stop) = crossbeam_channel::bounded(0);
        let watch = DesktopAppearance {
            latest: Arc::new(AtomicU8::new(PENDING)),
            _keep: keep,
        };
        // A second window with a pending sample must not cause an existing
        // light terminal to flash dark and notify the child twice.
        assert_eq!(watch.sample(), None);
        for (value, expected) in [(0, None), (1, Some(false)), (2, Some(true))] {
            watch.latest.store(value, Ordering::Relaxed);
            assert_eq!(watch.sample(), Some(DesktopPreference { light: expected }));
        }
    }
}
