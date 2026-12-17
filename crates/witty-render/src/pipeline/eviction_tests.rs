//! An atlas eviction during a frame leaves the terminals prepared earlier in it behind; the frame
//! prepares them again before it is painted. A view the frame did not prepare is retired. CPU
//! only: `FrameMemory` stands in for the renderer.

use super::cpu::CpuState;
use super::frame::FrameMemory;
use super::{MAX_REBUILD_PASSES, ViewKey, any_behind, held_bytes, retire, until_current};
use crate::atlas::{MAX_CACHE_ENTRIES, TEST_FAMILY, test_atlas};
use crate::color::Palette;
use crate::grid::GridView;
use witty_config::ColorScheme;
use witty_protocol::TerminalId;
use std::collections::HashMap;

const VP: [f32; 2] = [80.0, 48.0];

/// One terminal's renderer memory and grid.
struct Term {
    frame: FrameMemory,
    grid: GridView,
}

impl Term {
    fn new() -> Self {
        Self::sized(4, 3)
    }

    fn sized(cols: u16, rows: u16) -> Self {
        Self {
            frame: FrameMemory::new(u64::MAX),
            grid: GridView::new(cols, rows),
        }
    }

    /// Prepares as `GridRenderer::prepare` does: plans at `epoch`, then settles at `settled`,
    /// the epoch its rows ended at (later than `epoch` when the atlas evicted during the build
    /// and the renderer rebuilt itself). Returns whether the plan rebuilt every row.
    fn prepare(&mut self, epoch: u64, settled: u64) -> bool {
        let palette = Palette::new(&ColorScheme::default());
        let full = self
            .frame
            .plan(&mut self.grid, epoch, VP, &palette)
            .expect("a drawable grid")
            .full;
        self.frame.settle(Some(settled));
        full
    }
}

/// Evicts `cpu`'s atlas as `glyph_cache_is_bounded` does: more distinct all-blank keys than the
/// glyph cache holds.
fn overflow_the_cache(cpu: &mut CpuState) {
    let before = cpu.epoch();
    for i in 0..(MAX_CACHE_ENTRIES + 100) {
        let key: String = (0..18)
            .map(|b| if i >> b & 1 == 1 { ' ' } else { '\0' })
            .collect();
        cpu.atlas_mut().glyph(&key, false, false);
    }
    assert!(cpu.epoch() > before, "the overflow evicted the atlas");
}

fn frames(terms: &mut [Term]) -> impl Iterator<Item = &mut FrameMemory> {
    terms.iter_mut().map(|t| &mut t.frame)
}

#[test]
fn an_eviction_marks_earlier_prepared_renderers_stale() {
    let mut cpu = CpuState::new(test_atlas(TEST_FAMILY), false, &ColorScheme::default());
    let (mut a, mut b) = (Term::new(), Term::new());
    let start = cpu.epoch();

    // A frame: `a` is prepared, then the atlas evicts while `b` builds; `b` rebuilt itself.
    a.prepare(start, start);
    let palette = Palette::new(&ColorScheme::default());
    assert!(b.frame.plan(&mut b.grid, start, VP, &palette).is_some());
    overflow_the_cache(&mut cpu);
    let now = cpu.epoch();
    b.frame.settle(Some(now));

    assert!(
        a.frame.take_behind(now),
        "a points at rects the eviction freed"
    );
    assert!(!b.frame.take_behind(now), "b rebuilt after the eviction");

    // The frame's second pass: `a` rebuilds every row, `b` nothing, and nothing is behind.
    assert!(a.prepare(now, now), "a rebuilds in full");
    assert!(!b.prepare(now, now), "b keeps its rows");
    let mut terms = [a, b];
    assert!(!any_behind(frames(&mut terms), cpu.epoch()));
}

#[test]
fn the_check_reads_each_renderer_prepared_since_the_last_check_once() {
    let mut terms = [Term::new(), Term::new()];
    terms[0].prepare(0, 0);
    terms[1].prepare(0, 0);
    // Both are behind: a short-circuiting fold would leave terms[1]'s mark set.
    assert!(any_behind(frames(&mut terms), 1), "both are behind");
    assert!(
        !any_behind(frames(&mut terms), 1),
        "nothing was prepared since the last check"
    );
}

#[test]
fn an_eviction_in_the_first_middle_or_last_terminal_rebuilds_the_ones_before_it() {
    for evicting in 0..3 {
        let mut terms = [Term::new(), Term::new(), Term::new()];
        let mut epoch = 0;
        for t in &mut terms {
            t.prepare(epoch, epoch);
        }
        any_behind(frames(&mut terms), epoch);

        let (mut passes, mut evicted) = (0, false);
        let mut full = [false; 3];
        let current = until_current(|| {
            passes += 1;
            for (i, t) in terms.iter_mut().enumerate() {
                if i == evicting && !evicted {
                    evicted = true;
                    t.prepare(epoch, epoch + 1);
                    epoch += 1;
                } else {
                    full[i] |= t.prepare(epoch, epoch) && passes > 1;
                }
            }
            !any_behind(frames(&mut terms), epoch)
        });
        assert!(current, "evicting in terms[{evicting}]");
        let want = if evicting == 0 { 1 } else { 2 };
        assert_eq!(passes, want, "evicting in terms[{evicting}]");
        for (i, rebuilt) in full.iter().enumerate() {
            assert_eq!(
                *rebuilt,
                i < evicting,
                "evicting in terms[{evicting}]: terms[{i}]'s second pass"
            );
        }
    }
}

#[test]
fn a_hidden_terminal_does_not_hold_the_frame_and_rebuilds_when_shown() {
    let (mut shown, mut hidden) = (Term::new(), Term::new());
    shown.prepare(0, 0);
    hidden.prepare(0, 0);
    let mut terms = [shown, hidden];
    any_behind(frames(&mut terms), 0);

    // The hidden terminal is not prepared this frame; the shown one evicts.
    terms[0].prepare(0, 1);
    assert!(
        !any_behind(frames(&mut terms), 1),
        "a terminal not prepared this frame is not painted in it"
    );
    assert!(terms[1].prepare(1, 1), "shown again, it rebuilds in full");
}

#[test]
fn an_atlas_that_evicts_on_every_pass_gives_up_after_the_bound() {
    let mut terms = [Term::new(), Term::new()];
    let mut epoch = 0;
    let mut passes = 0;
    let current = until_current(|| {
        passes += 1;
        terms[0].prepare(epoch, epoch);
        terms[1].prepare(epoch, epoch + 1);
        epoch += 1;
        !any_behind(frames(&mut terms), epoch)
    });
    assert!(!current, "still behind: the app requests a repaint");
    assert_eq!(passes, MAX_REBUILD_PASSES);
    assert!(
        terms[0].prepare(epoch, epoch),
        "the next frame rebuilds it in full"
    );
}

#[test]
fn a_renderer_removed_during_the_frame_is_not_waited_for() {
    let (a, b) = (TerminalId::from(1), TerminalId::from(2));
    let mut terms: HashMap<TerminalId, Term> = [(a, Term::new()), (b, Term::new())].into();
    for t in terms.values_mut() {
        t.prepare(0, 0);
    }
    any_behind(terms.values_mut().map(|t| &mut t.frame), 0);

    if let Some(t) = terms.get_mut(&a) {
        t.prepare(0, 0);
    }
    if let Some(t) = terms.get_mut(&b) {
        t.prepare(0, 1);
    }
    terms.remove(&a);
    assert!(
        !any_behind(terms.values_mut().map(|t| &mut t.frame), 1),
        "the behind renderer is gone"
    );
}

/// A view map as `RenderResources` keeps one, `Term` standing in for the renderer.
type Views = HashMap<ViewKey, Term>;

fn pane(id: u64) -> ViewKey {
    ViewKey::Terminal(TerminalId::from(id))
}

/// `RenderResources::retire_unprepared` on `views`.
fn retire_views(views: &mut Views) {
    retire(views, |t| &mut t.frame);
}

/// `RenderResources::held_bytes` of `views`.
fn held(views: &Views) -> u64 {
    held_bytes(views.values().map(|t| &t.frame))
}

fn view(views: &mut Views, key: ViewKey) -> &mut Term {
    views.get_mut(&key).expect("the view is kept")
}

#[test]
fn a_view_not_prepared_is_retired_and_the_others_stay() {
    // Eleven tabs of 200x50, each shown once; then frames that show tab 0 alone.
    let mut views: Views = (0..11).map(|i| (pane(i), Term::sized(200, 50))).collect();
    for t in views.values_mut() {
        t.prepare(0, 0);
    }
    retire_views(&mut views);
    assert_eq!(views.len(), 11, "every view was prepared");
    assert_eq!(held(&views), 11 * 3_150_200);

    view(&mut views, pane(0)).prepare(0, 0);
    retire_views(&mut views);
    assert_eq!(views.keys().copied().collect::<Vec<_>>(), [pane(0)]);
    assert_eq!(
        held(&views),
        3_150_200,
        "the ten hidden views give back 31,502,000 bytes"
    );
    assert!(
        !view(&mut views, pane(0)).prepare(0, 0),
        "the view kept is the one drawn: nothing rebuilds"
    );
    retire_views(&mut views);
    assert_eq!(views.len(), 1);
}

#[test]
fn retiring_twice_in_a_row_retires_every_view() {
    let mut views: Views = [(pane(1), Term::new()), (pane(2), Term::new())].into();
    for t in views.values_mut() {
        t.prepare(0, 0);
    }
    retire_views(&mut views);
    assert_eq!(views.len(), 2);
    // No prepare between the two calls: nothing was prepared since the last.
    retire_views(&mut views);
    assert!(views.is_empty());
    assert_eq!(held(&views), 0);
    retire_views(&mut views);
    assert!(views.is_empty(), "an empty map stays empty");
}

#[test]
fn the_preview_and_the_pane_of_one_terminal_retire_apart() {
    let (t, preview) = (pane(7), ViewKey::OverviewPreview);
    let mut views: Views = [(t, Term::sized(80, 24)), (preview, Term::sized(40, 12))].into();
    for v in views.values_mut() {
        v.prepare(0, 0);
    }
    retire_views(&mut views);
    assert_eq!(views.len(), 2, "both drawn");

    // The Overview covers the tab: only the preview is drawn, and the pane retires alone.
    view(&mut views, preview).prepare(0, 0);
    retire_views(&mut views);
    assert_eq!(views.keys().copied().collect::<Vec<_>>(), [preview]);

    // The Overview closes: the pane is shown again, new, and the preview retires alone.
    let shown = views.entry(t).or_insert_with(|| Term::sized(80, 24));
    assert!(shown.prepare(0, 0), "a new renderer builds every row");
    retire_views(&mut views);
    assert_eq!(views.keys().copied().collect::<Vec<_>>(), [t]);
}

#[test]
fn a_retired_view_shown_again_rebuilds_in_full() {
    let (a, b) = (pane(1), pane(2));
    let mut views: Views = [(a, Term::new()), (b, Term::new())].into();
    for v in views.values_mut() {
        v.prepare(0, 0);
    }
    any_behind(views.values_mut().map(|t| &mut t.frame), 0);
    retire_views(&mut views);

    // A frame that hides `b` retires it.
    view(&mut views, a).prepare(0, 0);
    any_behind(views.values_mut().map(|t| &mut t.frame), 0);
    retire_views(&mut views);
    assert!(!views.contains_key(&b));

    // `b` is shown again in a frame whose atlas evicts after `b` built its rows: the frame
    // prepares it again, in full both times, and nothing is behind.
    let (mut epoch, mut passes, mut b_full) = (0, 0, Vec::new());
    let current = until_current(|| {
        passes += 1;
        let shown = views.entry(b).or_insert_with(Term::new);
        b_full.push(shown.prepare(epoch, epoch));
        if passes == 1 {
            view(&mut views, a).prepare(epoch, epoch + 1);
            epoch += 1;
        } else {
            view(&mut views, a).prepare(epoch, epoch);
        }
        !any_behind(views.values_mut().map(|t| &mut t.frame), epoch)
    });
    assert!(current);
    assert_eq!(passes, 2, "the eviction repeats the pass once");
    assert_eq!(b_full, [true, true], "new, then behind the eviction");

    // Adversarial: views prepared in a pass `prepare_until_current` repeated (the check between
    // passes clears its own mark) are not retired.
    retire_views(&mut views);
    assert_eq!(views.len(), 2);
    assert!(
        !view(&mut views, b).prepare(epoch, epoch),
        "b kept its rows"
    );
}
