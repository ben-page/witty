//! `atlas/system_font_db`: loading the system's font database and locale, the first thing
//! `Atlas::new` does and the work a window waits for before its first frame (`RenderShared::new`
//! builds the atlas as the window starts). It reads the machine's installed fonts, so its number
//! is this machine's; it needs no GPU. Fails, naming what is missing, when the system has no font.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::hint::black_box;
use std::time::Duration;

use cosmic_text::FontSystem;
use criterion::{Criterion, criterion_group, criterion_main};

fn atlas(c: &mut Criterion) {
    let (_, db) = FontSystem::new().into_locale_and_db();
    assert!(
        !db.is_empty(),
        "needs system fonts: the system font database is empty"
    );
    let mut group = c.benchmark_group("atlas");
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(3));
    group.bench_function("system_font_db", |b| {
        // Dropping the database is not part of the load: it is dropped untimed.
        b.iter_with_large_drop(|| black_box(FontSystem::new().into_locale_and_db()));
    });
    group.finish();
}

criterion_group!(benches, atlas);
criterion_main!(benches);
