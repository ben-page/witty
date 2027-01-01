//! What every store does with a damaged file that cannot be moved aside.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use witty_core::git::local::{FetchSettings, Store as _};
use witty_core::git::trust::Store as _;
use witty_core::hosting::{HostingPrefs, HostingPrefsStore as _};
use witty_core::messaging::SavedMailbox;
use witty_core::{
    ClientState, ClientStateStore as _, ConsentStore as _, LayoutStore as _, MailboxStore as _,
    MessagingAnswers, MessagingStore as _, SavedLayout, SessionStore as _, StoreError,
};

use crate::*;

/// What one of a store's two calls gives.
type Call = Box<dyn Fn() -> Result<(), StoreError>>;

/// A store's file in `$dir`, its load, and its save of `$empty`.
macro_rules! store {
    ($dir:expr, $file:literal, $store:ty, $load:ident, $save:ident, $empty:expr) => {{
        let store = std::rc::Rc::new(<$store>::new($dir));
        let loads = store.clone();
        let load: Call = Box::new(move || loads.$load().map(drop));
        let save: Call = Box::new(move || store.$save($empty));
        ($file, load, save)
    }};
}

/// Every store but the workspace manager's. That one loads its file for each change, and makes no change when it can't.
fn stores(dir: &Path) -> Vec<(&'static str, Call, Call)> {
    vec![
        store!(dir, "git-settings.json", JsonGitSettings, load, save, &[]),
        store!(
            dir,
            "git-fetch.json",
            JsonGitSettings,
            load_fetch,
            save_fetch,
            &FetchSettings::default()
        ),
        store!(dir, "git-trust.json", JsonGitTrust, load, save, &[]),
        store!(
            dir,
            "hosting-prefs.json",
            JsonHostingPrefs,
            load,
            save,
            &HostingPrefs::default()
        ),
        store!(
            dir,
            "recently-closed.json",
            JsonSessionStore,
            load,
            save,
            &[]
        ),
        store!(dir, "agent-consent.json", JsonConsentStore, load, save, &[]),
        store!(
            dir,
            "agent-messaging-consent.json",
            JsonMessagingStore,
            load,
            save,
            &MessagingAnswers::default()
        ),
        store!(
            dir,
            "agent-messages.json",
            JsonMailboxStore,
            load,
            save,
            &SavedMailbox::default()
        ),
        store!(
            dir,
            "client-state.json",
            JsonClientStateStore,
            load,
            save,
            &ClientState::default()
        ),
        store!(
            dir,
            "layouts.json",
            JsonLayoutStore,
            load,
            save,
            &SavedLayout::default()
        ),
    ]
}

/// The names of the files in `dir` that hold `text`.
fn holding(dir: &Path, text: &str) -> Vec<String> {
    let files = fs::read_dir(dir).unwrap().map(|e| e.unwrap());
    files
        .filter(|e| fs::read_to_string(e.path()).is_ok_and(|t| t == text))
        .map(|e| e.file_name().into_string().unwrap())
        .collect()
}

/// The folder allows no new name while the file is loaded, so it stays where the next save writes.
#[test]
fn no_store_writes_over_a_damaged_file_it_could_not_move() {
    const DAMAGED: &str = r#"{"version": 1, "what the user"#;
    for i in 0..stores(Path::new("unused")).len() {
        let dir = tempfile::tempdir().unwrap();
        let (file, load, save) = stores(dir.path()).swap_remove(i);
        fs::write(dir.path().join(file), DAMAGED).unwrap();
        let chmod = |mode| {
            fs::set_permissions(dir.path(), fs::Permissions::from_mode(mode)).unwrap();
        };

        chmod(0o500);
        let loaded = load();
        // Some stores make their folder writable again as they save, and then this one works.
        let first = save();
        chmod(0o700);
        assert!(
            matches!(loaded, Err(StoreError::Corrupt(_))),
            "{file}: {loaded:?}"
        );
        assert_eq!(holding(dir.path(), DAMAGED).len(), 1, "{file}: {first:?}");

        save().unwrap();
        let kept = holding(dir.path(), DAMAGED);
        assert_eq!(kept.len(), 1, "{file}: {kept:?}");
        assert!(kept[0].starts_with(&format!("{file}.unread-")), "{kept:?}");
        load().unwrap();
    }
}
