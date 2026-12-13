//! Fault injection for the upgrade abort tests (ADR-0037), built only with the `takeover-faults` feature (`cargo
//! test` turns it on; a shipped build never has it, and `install.sh` builds without it).
//!
//! `JETTY_TAKEOVER_FAIL=<stage>`: an upgrade's new server gives up at that stage (`jetty_server::TakeoverStage`'s
//! names: `hello`, `state`, `terminals`, `restore`, `ready`), as a real failure there would: the older server is told
//! `Abort` and serves on. The starter passes its whole environment to the server the keeper starts, so a test sets it
//! on the starter.

use jetty_server::TakeoverStage;

/// The environment variable naming the stage.
pub const FAIL_VAR: &str = "JETTY_TAKEOVER_FAIL";

/// The stage `JETTY_TAKEOVER_FAIL` names, if it is set to one (a name that is none is logged and ignored).
#[must_use]
pub fn fail_at() -> Option<TakeoverStage> {
    stage(std::env::var(FAIL_VAR).ok().as_deref())
}

fn stage(value: Option<&str>) -> Option<TakeoverStage> {
    let value = value?;
    let stage = TakeoverStage::from_name(value);
    if stage.is_none() {
        tracing::warn!(value, "{FAIL_VAR} names no stage; ignored");
    }
    stage
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_stage_is_named_as_the_variable_gives_it() {
        for s in TakeoverStage::ALL {
            assert_eq!(stage(Some(s.name())), Some(s));
        }
        assert_eq!(stage(Some("ready")), Some(TakeoverStage::Ready));
        assert_eq!(stage(Some("nowhere")), None);
        assert_eq!(stage(None), None);
    }
}
