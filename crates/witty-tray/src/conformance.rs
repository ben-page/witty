//! Shared checks for tray service ports.

use crate::Starter;

/// Check one refused start and two fresh services on the same starter. Arrange
/// for just the next attempt to fail. Each service must work before being
/// dropped, as when the user switches it off and back on.
///
/// # Panics
/// If the first attempt succeeds, a later one fails or `exercise` fails.
pub fn starter<T>(starter: &impl Starter<T>, mut exercise: impl FnMut(&T)) {
    assert!(
        starter.start().is_none(),
        "expected the starter to report a failed start"
    );
    for _ in 0..2 {
        let Some(service) = starter.start() else {
            panic!("expected a fresh service after refusal");
        };
        exercise(&service);
    }
}
