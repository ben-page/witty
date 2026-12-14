//! Why a measurement failed.

use crate::probe::ProbeError;
use crate::target::TargetError;

/// Why a measurement failed.
#[derive(Debug, thiserror::Error)]
pub enum MeasureError {
    /// The cancel flag was set; nothing further was typed.
    #[error("cancelled")]
    Cancelled,
    /// The target could not be started.
    #[error("starting {label}")]
    Launch {
        /// The target.
        label: String,
        /// Why.
        #[source]
        source: TargetError,
    },
    /// The target exited before calibration, before sampling, or between
    /// samples; nothing more was typed.
    #[error("{label} is not running; stopped before typing into it")]
    TargetExited {
        /// The target.
        label: String,
        /// Which process exited, and how.
        #[source]
        source: TargetError,
    },
    /// Calibration or sampling failed.
    #[error("measuring {label}")]
    Probe {
        /// The target.
        label: String,
        /// Why.
        #[source]
        source: ProbeError,
    },
}

impl MeasureError {
    /// True if the measurement stopped because the cancel flag was set.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_measure_error_reads_as_before() {
        let target = || TargetError::Io {
            context: "reading /proc/net/unix",
            source: std::io::Error::other("x"),
        };
        let label = || "jetty".to_string();
        let cancelled = MeasureError::Cancelled;
        let launch = MeasureError::Launch {
            label: label(),
            source: target(),
        };
        let exited = MeasureError::TargetExited {
            label: label(),
            source: target(),
        };
        let probe = MeasureError::Probe {
            label: label(),
            source: ProbeError::Cancelled,
        };
        assert_eq!(cancelled.to_string(), "cancelled");
        assert_eq!(launch.to_string(), "starting jetty");
        assert_eq!(
            exited.to_string(),
            "jetty is not running; stopped before typing into it"
        );
        assert_eq!(probe.to_string(), "measuring jetty");
        assert!(cancelled.is_cancelled());
        assert!(!launch.is_cancelled());
        assert!(!exited.is_cancelled());
        assert!(!probe.is_cancelled());
    }
}
