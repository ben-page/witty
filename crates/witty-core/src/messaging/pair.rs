//! What a pair of agents has used of its limit, and whether the user stopped it.

use super::PartyId;

/// Two agents that exchanged messages, and what the user allows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    /// The one with the smaller id.
    pub a: PartyId,
    /// The one with the greater id.
    pub b: PartyId,
    /// Messages in both directions since the user last took part. It is no such number while
    /// [`answer_may_be_lost`](Self::answer_may_be_lost).
    pub count: u32,
    /// Set while the user has stopped the pair.
    pub stopped: Option<PairStop>,
}

/// The count of a pair that asks before its next message because an answer of the user may be lost. No limit is
/// greater, so changing the limit never lets such a pair go on by itself.
const ASK_FIRST: u32 = u8::MAX as u32;

/// How the user stopped a pair, which decides what lifts the stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairStop {
    /// By answering No in this agent's terminal. Enter there lifts it.
    Asked(PartyId),
    /// In Witty's own views. Only they lift it.
    View,
}

/// The two ids in order: the pair's key.
pub(super) fn key(a: PartyId, b: PartyId) -> (PartyId, PartyId) {
    (a.min(b), a.max(b))
}

impl Pair {
    pub(super) fn new(a: PartyId, b: PartyId) -> Self {
        let (a, b) = key(a, b);
        Self {
            a,
            b,
            count: 0,
            stopped: None,
        }
    }

    /// Whether the user is asked because an earlier answer of theirs may be lost, and not because of the limit.
    #[must_use]
    pub fn answer_may_be_lost(&self) -> bool {
        self.count >= ASK_FIRST
    }

    /// Has the pair ask before its next message, whatever the limit is or becomes.
    pub(super) fn ask_first(&mut self) {
        self.count = self.count.max(ASK_FIRST);
    }

    pub(super) fn has(&self, p: PartyId) -> bool {
        self.a == p || self.b == p
    }

    /// Whether forgetting the pair would change nothing.
    pub(super) fn is_blank(&self) -> bool {
        self.count == 0 && self.stopped.is_none()
    }

    /// Stops the pair. Two different stops add up to the one that only the views lift.
    pub(super) fn stop(&mut self, by: PairStop) {
        self.stopped = Some(match self.stopped {
            Some(old) if old != by => PairStop::View,
            _ => by,
        });
    }

    /// Takes over what `other`, the same two agents under an earlier id, has used: the higher count
    /// and any stop.
    pub(super) fn absorb(&mut self, other: &Self) {
        self.count = self.count.max(other.count);
        if let Some(by) = other.stopped {
            self.stop(by);
        }
    }
}
