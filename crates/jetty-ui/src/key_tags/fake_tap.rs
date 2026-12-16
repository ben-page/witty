//! A key tap a test fills.

use jetty_platform::{KeyMods, KeyRecord, KeyTap};

/// A key tap the test fills: clones share one queue, so a test keeps a clone to add records and set the modifiers
/// between frames while the tagger (or the app) owns another.
#[derive(Debug, Clone, Default)]
pub(crate) struct FakeTap(std::rc::Rc<std::cell::RefCell<FakeKeys>>);

/// What a [`FakeTap`] and its clones share.
#[derive(Debug, Default)]
struct FakeKeys {
    records: Vec<KeyRecord>,
    mods: Option<KeyMods>,
}

impl FakeTap {
    /// Queues `record` for the next drain.
    pub(crate) fn push(&self, record: KeyRecord) {
        self.0.borrow_mut().records.push(record);
    }

    /// Sets what `mods_now` answers.
    pub(crate) fn set_mods(&self, mods: Option<KeyMods>) {
        self.0.borrow_mut().mods = mods;
    }
}

impl KeyTap for FakeTap {
    fn drain(&mut self, out: &mut Vec<KeyRecord>) {
        out.append(&mut self.0.borrow_mut().records);
    }

    fn mods_now(&self) -> Option<KeyMods> {
        self.0.borrow().mods
    }
}
