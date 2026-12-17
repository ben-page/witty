//! What the Profiles and Shortcuts pages read from the draft ([`DraftSnapshot`]), kept from one
//! frame to the next ([`SnapshotCache`]): the settings with every edit are copied and the
//! profiles' shortcuts placed once per change to the draft, not once per frame. Pure.

use std::rc::Rc;

use witty_config::{Chord, Settings, join_command};

use super::draft::Draft;
use super::profiles::shortcuts_shown;

/// What the pages read from a draft, as it was at one revision.
#[derive(Debug, PartialEq)]
pub(crate) struct DraftSnapshot {
    /// The settings with every edit ([`Draft::candidate`]).
    pub(crate) candidate: Settings,
    /// Each profile's chord and what its row shows ([`shortcuts_shown`]), in
    /// the candidate's order, as `commands` is.
    pub(crate) shortcuts: Vec<(Option<Chord>, String)>,
    /// Each profile's command as its row shows it; `None` for the user's
    /// shell.
    pub(crate) commands: Vec<Option<String>>,
}

impl DraftSnapshot {
    /// The snapshot of `draft` as it is now.
    fn of(draft: &Draft) -> Self {
        let candidate = draft.candidate();
        let commands = candidate
            .profiles
            .iter()
            .map(|p| p.command.as_deref().map(join_command))
            .collect();
        Self {
            shortcuts: shortcuts_shown(&candidate),
            commands,
            candidate,
        }
    }
}

/// The last snapshot of one draft, with the revision it was built for.
#[derive(Default)]
pub(crate) struct SnapshotCache(Option<(u64, Rc<DraftSnapshot>)>);

impl SnapshotCache {
    /// The snapshot of `draft`, built again only when its
    /// [`revision`](Draft::revision) changed since the last call. Always
    /// called with the same draft: another's revisions say nothing of it.
    pub(crate) fn get(&mut self, draft: &Draft) -> Rc<DraftSnapshot> {
        let revision = draft.revision();
        if let Some((of, kept)) = &self.0
            && *of == revision
        {
            return Rc::clone(kept);
        }
        let built = Rc::new(DraftSnapshot::of(draft));
        self.0 = Some((revision, Rc::clone(&built)));
        built
    }
}

#[cfg(test)]
mod tests {
    use witty_config::{Action, Entry, SettingValue, ShortcutOwner, entry, parse_chord};
    use witty_platform::conformance::allocations;

    use super::*;
    use crate::settings_dialog::list_op::ListOp;
    use crate::settings_dialog::locked::LockedBy;
    use crate::settings_dialog::profiles::RowId;
    use crate::settings_dialog::profiles::test_support::base_list;

    /// A change to a draft, through one of its methods.
    type Change = fn(&mut Draft);

    /// The default settings with [`base_list`].
    fn base() -> Settings {
        let mut s = Settings::default();
        s.profiles = base_list();
        s
    }

    /// `tabs.style` and a value the base does not have.
    fn scroll() -> (&'static Entry, SettingValue) {
        let e = entry("tabs.style").expect("entry");
        (e, SettingValue::Str("scroll".into()))
    }

    /// The id of the row at `i`.
    fn id(d: &Draft, i: usize) -> RowId {
        d.profiles().id_at(i).expect("a row")
    }

    /// The profile at `i`, with an icon.
    fn with_icon(d: &Draft, i: usize) -> witty_config::Profile {
        let mut p = d.profiles().list()[i].clone();
        p.icon = Some("N".into());
        p
    }

    /// Who holds Notes' `ctrl+shift+k`.
    const NOTES: ShortcutOwner = ShortcutOwner::Profile(1);

    #[test]
    fn an_unchanged_draft_is_not_built_again() {
        let draft = Draft::new(base());
        let mut cache = SnapshotCache::default();
        let first = cache.get(&draft);
        let (second, n) = allocations(|| cache.get(&draft));
        assert_eq!(n, 0, "the second call");
        assert!(Rc::ptr_eq(&first, &second));
        assert_eq!(first.candidate, base());
        assert_eq!(first.shortcuts, shortcuts_shown(&base()));
        let commands = [None, Some("nvim notes.md"), Some("ssh 'my box'")];
        let built: Vec<_> = first.commands.iter().map(Option::as_deref).collect();
        assert_eq!(built, commands);
    }

    #[test]
    fn every_change_rebuilds_the_snapshot() {
        let changes: [(&str, Change); 14] = [
            ("set", |d| {
                let (e, v) = scroll();
                d.set(e, v);
            }),
            ("set_freeing", |d| {
                let (e, v) = scroll();
                d.set_freeing(e, v, &[NOTES]);
            }),
            ("set_profile", |d| {
                assert!(d.set_profile(id(d, 1), with_icon(d, 1)));
            }),
            ("set_profile_freeing", |d| {
                let action = ShortcutOwner::Action(Action::NewTab);
                assert!(d.set_profile_freeing(id(d, 1), with_icon(d, 1), &[action]));
            }),
            ("set_profile_freeing, the holder only", |d| {
                let same = d.profiles().list()[0].clone();
                assert!(d.set_profile_freeing(id(d, 0), same, &[NOTES]));
            }),
            ("set_shortcut_freeing", |d| {
                let chord = parse_chord("ctrl+shift+k").expect("a chord");
                d.set_shortcut_freeing(Action::NewTab, Some(chord), &[NOTES]);
            }),
            ("add_profile", |d| {
                d.add_profile();
            }),
            ("duplicate_profile", |d| {
                assert!(d.duplicate_profile(id(d, 1)).is_some());
            }),
            ("move_profile, up", |d| {
                assert!(d.move_profile(ListOp::Up(1)));
            }),
            ("move_profile, down", |d| {
                assert!(d.move_profile(ListOp::Down(1)));
            }),
            ("move_profile, remove", |d| {
                assert!(d.move_profile(ListOp::Remove(1)));
            }),
            ("shortcuts_mut", |d| {
                d.shortcuts_mut().set(&base(), Action::NewTab, None);
            }),
            ("rebase", |d| {
                let mut new = base();
                new.profiles[1].name = "Journal".into();
                d.rebase(new, None);
            }),
            ("rebase, locked", |d| {
                let mut new = base();
                new.profiles.truncate(1);
                d.rebase(new, Some(LockedBy::Keys));
            }),
        ];
        for (name, change) in changes {
            let mut draft = Draft::new(base());
            let mut cache = SnapshotCache::default();
            let before = cache.get(&draft);
            change(&mut draft);
            let after = cache.get(&draft);
            assert!(*after != *before, "{name} changes what the pages read");
            assert!(*after == DraftSnapshot::of(&draft), "{name}: built afresh");
        }
    }
}
