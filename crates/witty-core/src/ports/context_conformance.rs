//! The same context requests for resolving services and intentionally silent fixtures.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{
    ContextAnswer, ContextFolder, ContextKey, ContextService, ContextSink, ContextSpawner,
    TerminalId,
};
use crate::TerminalContext;

/// Checks a resolving service with an initially empty provider. `next` takes
/// the next sink answer. `change` gives one logical path a nonempty context
/// and returns that context.
///
/// # Panics
/// On an incorrect, missing or repeated answer.
pub fn context_service_conformance(
    service: &(impl ContextService + ?Sized),
    mut next: impl FnMut() -> ContextAnswer,
    change: impl FnOnce(&str) -> TerminalContext,
) {
    exercise(
        service,
        |expected| assert_eq!(next(), expected),
        |path| {
            let changed = change(path);
            assert_ne!(changed, TerminalContext::default());
            changed
        },
    );
}

/// Checks a null or recording service whose spawner deliberately supplies
/// no answers, even for probes. This does not test a resolving provider.
///
/// # Panics
/// If the service answers any request.
pub fn silent_context_service_conformance(spawner: impl ContextSpawner) {
    #[derive(Default)]
    struct Sink(AtomicBool);
    impl ContextSink for Sink {
        fn context(&self, _: ContextAnswer) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let sink = Arc::new(Sink::default());
    let service = Box::new(spawner).start(sink.clone());
    exercise(&*service, |_| {}, |_| TerminalContext::default());
    drop(service);
    assert!(!sink.0.load(Ordering::SeqCst), "unexpected context answer");
}

fn exercise(
    service: &(impl ContextService + ?Sized),
    mut expect: impl FnMut(ContextAnswer),
    change: impl FnOnce(&str) -> TerminalContext,
) {
    let terminal = TerminalId::from(17);
    let key = ContextKey::Terminal(terminal);
    let mut folder = ContextFolder::as_given("/work/project".into());
    let empty = TerminalContext::default();

    service.locate(key, folder.clone());
    expect(ContextAnswer {
        key,
        folder: folder.clone(),
        ctx: empty.clone(),
    });

    // Neither an identical request nor an unchanged refresh owes an answer.
    // The probe gives the next expected answer a distinct key and folder.
    service.locate(key, folder.clone());
    service.refresh(terminal);
    let probe = ContextKey::Probe(31);
    let other = ContextFolder::as_given("/other".into());
    service.locate(probe, other.clone());
    expect(ContextAnswer {
        key: probe,
        folder: other,
        ctx: empty,
    });

    let changed = change(&folder.logical);
    service.refresh(terminal);
    expect(ContextAnswer {
        key,
        folder: folder.clone(),
        ctx: changed.clone(),
    });

    // Learning the canonical path owes an answer even for the same context.
    folder.canonical = Some("/src/project".into());
    service.locate(key, folder.clone());
    let answer = ContextAnswer {
        key,
        folder: folder.clone(),
        ctx: changed,
    };
    expect(answer.clone());

    // A forgotten terminal must get a first answer again.
    service.forget(terminal);
    service.refresh(terminal);
    service.locate(key, folder);
    expect(answer);
    service.forget(terminal);
}
