//! A panic that escapes the router's containment (#427): one before the loop starts (the start-up steps of `run`,
//! the restore's recovery), in the loop's own code, or while a turn's panic is handled. The router thread runs the
//! router's whole life under one more guard ([`Router::run_guarded`]), which catches such a panic with the router
//! still owned, so no unwind drops it: dropping a terminal's handle hangs its program up, which would leave the
//! keeper nothing to hand over. The panic is handled as a turn's panic no terminal is blamed for
//! ([`Router::after_escape`]), and the router then ends as the loop's ends do ([`Router::conclude`]): with a keeper
//! that keeps the terminals, nothing of the router is dropped, and the server the keeper starts next takes them
//! over.

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};

use super::panics::{contained, panic_text};
use super::{Router, RouterEnd};

impl Router {
    /// Runs `body` on the router, the router thread's whole work, then lets go of the router as the end says
    /// ([`conclude`](Self::conclude)). A panic in `body` is caught with the router still owned and handled
    /// ([`after_escape`](Self::after_escape)); it never unwinds through the router.
    pub(crate) fn run_guarded(mut self, body: impl FnOnce(&mut Router) -> RouterEnd) -> RouterEnd {
        let end = match panic::catch_unwind(AssertUnwindSafe(|| body(&mut self))) {
            Ok(end) => end,
            Err(p) => {
                tracing::error!(
                    panic = panic_text(&*p),
                    "a panic escaped the router's containment"
                );
                self.after_escape(&*p)
            }
        };
        self.conclude(end)
    }

    /// After a panic that escaped the loop's turns: what the loop does after a turn's panic no terminal is blamed
    /// for. Handed over, the router ends as handed over; taking over from an older server, it gives the takeover up
    /// and ends as aborted; else it stops listening and leaves every terminal to a keeper that keeps them, or ends
    /// everything ([`after_panic`](Self::after_panic)). Never unwinds: every step is contained. What a step that
    /// panicked left is only let go of by [`conclude`](Self::conclude), which drops nothing once the terminals are
    /// left to the keeper.
    pub(super) fn after_escape(&mut self, panic: &(dyn Any + Send)) -> RouterEnd {
        // Two flags read; a panic here (none is expected) leaves the takeover's state unknown, and the router ends
        // as after any other panic.
        let (handed_over, incoming) = contained("reading the takeover's state", || {
            (self.takeover.handed_over(), self.takeover.is_incoming())
        })
        .unwrap_or((false, false));
        // Past `Ready` everything is the new server's: nothing here may end it.
        if handed_over {
            tracing::error!("a panic while handing over; exiting as handed over");
            return RouterEnd::HandedOver;
        }
        // Before it took over, the terminals built are the older server's: none may end.
        if incoming {
            contained("giving up the takeover after a panic", || {
                self.abort_incoming("this server panicked");
            });
            return RouterEnd::Aborted;
        }
        // With no terminal blamed the router never goes on; a panic that escapes `after_panic`'s own containment
        // leaves `left_to_keeper` as it was when the panic came (it is set before the terminals are left).
        contained("handling a panic that escaped", || {
            self.after_panic(None, panic)
        });
        RouterEnd::Panicked
    }
}

#[cfg(test)]
mod tests;
