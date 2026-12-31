//! The tray's update for a new Overview, through the bench hook `UpdateBench` (no bus).
//!
//! - `tray/update_20x10`: an Overview of 20 workspaces of 10 terminals (two tabs of five), in
//!   which one terminal's status changed since the last (Working and Needs you in turn), so every
//!   step runs each time: the notification policy walks all 200 terminals and decides one
//!   notification, the menu model is rebuilt (its count changed), and the tray item's model is
//!   built with the badge painted into each of the icon's three sizes (22, 24 and 32 pixels).
//!   Sending over the bus is not timed.
//!
//! Setup (the views and the icons) stays outside the timed region. Ids are compared across plans,
//! so do not rename them.

// Fills wire structs from `Default` and sets the fields a case needs, as the crate's tests do.
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::field_reassign_with_default
)]

use std::hint::black_box;
use std::time::Instant;

use criterion::{Criterion, criterion_group, criterion_main};
use witty_protocol::{
    OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace, StatusView, TabId, TerminalId,
    WindowId, WireName, WirePath, WireVec, WorkspaceId,
};
use witty_tray::UpdateBench;

const WORKSPACES: u64 = 20;
const TABS: u64 = 2;
const TERMINALS_PER_TAB: u64 = 5;

/// The statuses the terminals cycle through, so the menu and the count see a mix.
const STATUSES: [StatusView; 5] = [
    StatusView::Idle,
    StatusView::Working,
    StatusView::Done,
    StatusView::NewOutput,
    StatusView::Idle,
];

fn terminal(n: u64, status: StatusView) -> OverviewTerminal {
    let mut t = OverviewTerminal::default();
    t.view.id = TerminalId::from(n);
    t.view.status = status;
    t.view.title = WireName::cut(format!("cargo test --workspace — project-{n:03}"));
    t.view.cwd = WirePath::new(format!("/home/user/Solutions/project-{n:03}/crates/core"));
    t.busy = status == StatusView::Working;
    t
}

/// 20 workspaces of 10 terminals; terminal 1 is in `first`.
fn overview(first: StatusView) -> OverviewView {
    let mut n = 0;
    let workspaces = (1..=WORKSPACES)
        .map(|w| {
            let tabs = (1..=TABS)
                .map(|tab| {
                    let terminals = (0..TERMINALS_PER_TAB)
                        .map(|i| {
                            n += 1;
                            let status = if n == 1 {
                                first
                            } else {
                                STATUSES[usize::try_from(i).unwrap()]
                            };
                            terminal(n, status)
                        })
                        .collect::<Vec<_>>();
                    let mut t = OverviewTab::default();
                    t.id = TabId::from(w * 10 + tab);
                    t.title = WireName::cut(format!("tab {tab}"));
                    t.terminals = WireVec::cut(terminals);
                    t
                })
                .collect::<Vec<_>>();
            let mut ws = OverviewWorkspace::default();
            ws.id = WorkspaceId::from(w);
            ws.name = WireName::cut(format!("workspace {w}"));
            ws.window = (w <= 3).then(|| WindowId::from(w));
            ws.tabs = WireVec::cut(tabs);
            ws
        })
        .collect::<Vec<_>>();
    let mut v = OverviewView::default();
    v.workspaces = WireVec::cut(workspaces);
    v
}

/// The tray icon's sizes as `apps/tray` sends them, opaque RGBA.
fn icons() -> Vec<(u32, Vec<u8>)> {
    [22u32, 24, 32]
        .into_iter()
        .map(|side| {
            (
                side,
                [0x30, 0x60, 0x90, 0xff].repeat((side * side) as usize),
            )
        })
        .collect()
}

fn update_20x10(c: &mut Criterion) {
    let views = [
        overview(StatusView::Working),
        overview(StatusView::NeedsYou),
    ];
    let terminals: usize = views[0]
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter())
        .map(|t| t.terminals.len())
        .sum();
    assert_eq!(terminals, 200, "tray/update_20x10 needs 200 terminals");
    let mut tray = UpdateBench::new(icons());
    let now = Instant::now();
    // The first view only primes the policy.
    tray.update(&views[0], now);
    // A change of terminal 1 must rebuild the pixmaps, or the id times less than it says.
    assert!(
        tray.update(&views[1], now) > 0,
        "tray/update_20x10: a status change built no pixmaps"
    );
    // Starts at the view other than the last one taken.
    let mut i = 1;
    c.bench_function("tray/update_20x10", |b| {
        b.iter(|| {
            i ^= 1;
            black_box(tray.update(black_box(&views[i]), now))
        });
    });
}

criterion_group!(benches, update_20x10);
criterion_main!(benches);
