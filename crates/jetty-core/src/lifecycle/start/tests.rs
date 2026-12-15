use crate::layout::SplitDir;
use crate::lifecycle::Effect;
use crate::lifecycle::test_support::{first_terminal, two_windows, w};
use crate::time::UnixSeconds;

fn count(fx: &[Effect], e: &Effect) -> usize {
    fx.iter().filter(|x| *x == e).count()
}

fn spawned(fx: &[Effect]) -> crate::ids::TerminalId {
    fx.iter()
        .find_map(|e| match e {
            Effect::SpawnTerminal { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_terminal_that_never_started_leaves_no_session() {
    let (mut m, a, _) = two_windows();
    let before = m.recently_closed().len();
    let tabs = m.workspace(a).unwrap().tabs.len();
    let active = m.workspace(a).unwrap().active_tab;
    let id = spawned(&m.new_tab(a, None));
    assert_eq!(m.workspace(a).unwrap().tabs.len(), tabs + 1);
    let fx = m.drop_unstarted(id, UnixSeconds(9));
    assert_eq!(m.recently_closed().len(), before);
    assert!(m.terminal(id).is_none());
    let wk = m.workspace(a).unwrap();
    assert_eq!(wk.tabs.len(), tabs);
    assert_eq!(wk.active_tab, active);
    assert!(fx.contains(&Effect::WorkspaceChanged(a)));
    assert!(!fx.contains(&Effect::PersistRecentlyClosed));
    assert!(!fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
}

#[test]
fn the_unstarted_half_of_a_split_leaves_the_first_terminal_focused() {
    let (mut m, a, _) = two_windows();
    let t0 = first_terminal(&m, a);
    let id = spawned(&m.split(a, t0, SplitDir::Right, None));
    m.drop_unstarted(id, UnixSeconds(9));
    let tab = &m.workspace(a).unwrap().tabs[0];
    assert_eq!(tab.layout.terminals(), vec![t0]);
    assert_eq!(tab.focused, t0);
    assert_eq!(m.recently_closed().len(), 0);
}

#[test]
fn dropping_an_unknown_terminal_does_nothing() {
    let (mut m, a, _) = two_windows();
    let id = spawned(&m.new_tab(a, None));
    m.drop_unstarted(id, UnixSeconds(9));
    let before = m.saved_layout();
    assert_eq!(m.drop_unstarted(id, UnixSeconds(10)), vec![]);
    assert_eq!(m.saved_layout(), before);
}

#[test]
fn dropping_the_only_terminal_retires_the_workspace_without_a_record() {
    let (mut m, _, b) = two_windows();
    let t = first_terminal(&m, b);
    let fx = m.drop_unstarted(t, UnixSeconds(9));
    assert!(m.workspace(b).is_none());
    assert_eq!(
        count(
            &fx,
            &Effect::WorkspaceEnded {
                workspace: b,
                window: w(2)
            }
        ),
        1
    );
    assert_eq!(m.recently_closed().len(), 0);
    assert!(!fx.contains(&Effect::PersistRecentlyClosed));
    assert!(!fx.iter().any(|e| matches!(e, Effect::KillTerminal(_))));
}

#[test]
fn retiring_with_a_scratch_records_only_the_scratch() {
    let (mut m, _, b) = two_windows();
    m.toggle_scratch(b, None);
    let scratch = m.workspace(b).unwrap().scratch.unwrap().terminal;
    let t = first_terminal(&m, b);
    let fx = m.drop_unstarted(t, UnixSeconds(9));
    assert!(m.workspace(b).is_none());
    assert_eq!(m.recently_closed().len(), 1);
    assert_eq!(count(&fx, &Effect::PersistRecentlyClosed), 1);
    assert_eq!(count(&fx, &Effect::KillTerminal(scratch)), 1);
    assert_eq!(count(&fx, &Effect::KillTerminal(t)), 0);
}
