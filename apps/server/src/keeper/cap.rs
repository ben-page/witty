//! How many messages the link's backlog holds: a share of the descriptor limit (#604).

use super::QUEUE_CAP;

/// The fewest messages the backlog holds, however low the descriptor limit: below it, a burst of new tabs would end
/// the link.
const QUEUE_CAP_MIN: usize = 16;

/// The most messages the link's backlog holds under the soft descriptor limit `limit` (`None` when unlimited): an
/// eighth of it, from [`QUEUE_CAP_MIN`] to [`QUEUE_CAP`]. A backlog of `Register`s, 2 descriptors each, then holds at
/// most a quarter of the limit's descriptors, and leaves the rest to the terminals and windows. Bound: that holds from
/// a limit of 128; below it the floor holds more (half the limit at 64, all of it at 32).
pub(super) fn queue_cap(limit: Option<u64>) -> usize {
    let Some(limit) = limit else {
        return QUEUE_CAP;
    };
    usize::try_from(limit / 8)
        .unwrap_or(QUEUE_CAP)
        .clamp(QUEUE_CAP_MIN, QUEUE_CAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An eighth of the limit, never under 16 nor over 1024; no limit is the most.
    #[test]
    fn the_backlog_follows_the_descriptor_limit() {
        assert_eq!(queue_cap(None), 1024);
        assert_eq!(queue_cap(Some(1024)), 128);
        assert_eq!(queue_cap(Some(64)), 16);
        assert_eq!(queue_cap(Some(u64::MAX)), 1024);
    }
}
