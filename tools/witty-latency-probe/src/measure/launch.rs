//! The ports a measured target implements: starting it and asking whether it
//! still runs.

use super::SampleTimes;
use crate::target::TargetError;

/// Port: something that starts a fresh terminal under test.
pub trait Launch {
    /// Keeps the terminal alive; dropping it stops the terminal.
    type Running: Alive;
    /// A short name for messages.
    fn label(&self) -> &str;
    /// Starts the terminal, maximized if `maximized`.
    ///
    /// # Errors
    /// Any error starting it.
    fn launch(&self, maximized: bool) -> Result<Self::Running, TargetError>;
}

/// A started terminal that can say whether it is still running, and that
/// may keep the probe's samples beside its own trace.
pub trait Alive {
    /// `Ok` while every process of the terminal is running.
    ///
    /// # Errors
    /// An error naming the process that exited (or the query that failed).
    fn check_alive(&mut self) -> Result<(), TargetError>;

    /// Keeps the block's samples, once sampling has ended, if this launch
    /// writes a latency trace that they anchor (the `witty` preset writes them
    /// to `probe-<n>.log` beside its `witty-<n>.log`). Others ignore them.
    ///
    /// # Errors
    /// A failed write loses only the trace's anchor; the measurement's
    /// result stands.
    fn record_samples(&mut self, _samples: &[SampleTimes]) -> Result<(), TargetError> {
        Ok(())
    }

    /// Stops the terminal and finishes what its drop would have to do
    /// silently (the `witty` preset copies its logs out of its private
    /// directory).
    ///
    /// # Errors
    /// What that last step could not do; the terminal is stopped either way.
    fn stop(self) -> Result<(), TargetError>
    where
        Self: Sized,
    {
        Ok(())
    }
}
