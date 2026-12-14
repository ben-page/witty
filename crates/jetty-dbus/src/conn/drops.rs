//! How a subscription logs the signals it drops: once when a run of drops starts, and the run's count when delivery
//! resumes, so a flood of signals to a slow consumer is one warning, not one per signal.

/// A subscription's current run of dropped signals.
#[derive(Debug, Default)]
pub(super) struct DropLog {
    /// Signals dropped since the last one delivered.
    dropped: u64,
}

impl DropLog {
    /// Counts a dropped signal. True only for the first drop of a run: the one to warn about.
    pub(super) fn dropped(&mut self) -> bool {
        self.dropped = self.dropped.saturating_add(1);
        self.dropped == 1
    }

    /// Ends the run at a delivered signal: the run's count, once, when signals were dropped since the last
    /// delivery.
    pub(super) fn delivered(&mut self) -> Option<u64> {
        (self.dropped > 0).then(|| std::mem::take(&mut self.dropped))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_log_warns_once_per_run() {
        let mut log = DropLog::default();
        let warnings = (0..1000).filter(|_| log.dropped()).count();
        assert_eq!(warnings, 1);
        assert_eq!(log.delivered(), Some(1000));
        assert_eq!(log.delivered(), None);
        assert!(log.dropped(), "a new run warns again");
    }
}
