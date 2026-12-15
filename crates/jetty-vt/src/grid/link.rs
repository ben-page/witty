//! OSC 8 hyperlinks and the interning table that gives each distinct link a terminal-wide id.
//!
//! A link lives in the interned [`Style`](super::Style), so cells carry it through their style id with no storage of
//! their own. The table is collected with the styles: a link is live while a live style refers to it.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

/// A link's id, unique within one terminal. It is 32 bits wide, so no realistic stream exhausts it. The ids of links
/// no style refers to are reused after a collection; ask [`Terminal::link_at`](crate::Terminal::link_at) for a
/// link's URI and never keep a `LinkId` across feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LinkId(pub(crate) u32);

/// A link as the program gave it: the `id=` parameter, if any, and the URI. Equal links share one entry.
#[derive(Debug)]
pub(crate) struct Link {
    id: Option<Box<[u8]>>,
    uri: Box<str>,
}

impl Link {
    /// The URI.
    pub(crate) fn uri(&self) -> &str {
        &self.uri
    }

    /// Whether the program gave the link an `id`, which joins its runs anywhere on the screen.
    pub(crate) fn has_id(&self) -> bool {
        self.id.is_some()
    }

    /// The `id` the program gave the link, if any.
    pub(crate) fn id(&self) -> Option<&[u8]> {
        self.id.as_deref()
    }

    /// The link as a state round trip compares it: by its `id` and URI, never by where it is interned.
    #[cfg(test)]
    pub(crate) fn observe(&self) -> ObservedLink {
        let Self { id, uri } = self;
        ObservedLink {
            id: id.as_deref().map(<[u8]>::to_vec),
            uri: uri.to_string(),
        }
    }
}

/// What a state round trip compares of a link.
#[cfg(test)]
#[derive(Debug, PartialEq)]
pub(crate) struct ObservedLink {
    pub(crate) id: Option<Vec<u8>>,
    pub(crate) uri: String,
}

/// The bytes the table charges for a link of `text` bytes (URI and id): the text, held once, and a fixed share for
/// the slot, the shared allocation and the map node.
fn cost(text: usize) -> usize {
    const ENTRY_OVERHEAD: usize = 64;
    ENTRY_OVERHEAD + text
}

/// What a link is interned by, so the index can be searched with borrowed text and a hit allocates nothing.
trait LinkKey {
    fn key(&self) -> (Option<&[u8]>, &str);
}

impl LinkKey for Link {
    fn key(&self) -> (Option<&[u8]>, &str) {
        (self.id.as_deref(), &self.uri)
    }
}

impl LinkKey for (Option<&[u8]>, &str) {
    fn key(&self) -> (Option<&[u8]>, &str) {
        *self
    }
}

impl PartialEq for dyn LinkKey + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

impl Eq for dyn LinkKey + '_ {}

impl PartialOrd for dyn LinkKey + '_ {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for dyn LinkKey + '_ {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

/// An index key sharing its link with the slot, so each link's text is stored once.
#[derive(Debug)]
struct Shared(Arc<Link>);

impl<'a> Borrow<dyn LinkKey + 'a> for Shared {
    fn borrow(&self) -> &(dyn LinkKey + 'a) {
        &*self.0
    }
}

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Shared {}

impl PartialOrd for Shared {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Shared {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.key().cmp(&other.0.key())
    }
}

/// The bytes a table may hold before it first collects, and the smallest budget a collection sets for the next one.
const COLLECT_FLOOR_BYTES: usize = 4 << 20;

/// The most bytes (by [`cost`]) of live links a table holds. A collection frees only links no cell refers to, so
/// without a ceiling a stream could keep every held cell on its own 8 KiB link (4 KiB URI and 4 KiB id): 10 000
/// rows of scrollback at 200 columns would pin gigabytes. 64 MiB is far above real use (a 4 KiB URI on every row of
/// 10 000 rows of scrollback is 40 MiB) and small next to the server's memory.
const MAX_HELD_BYTES: usize = 64 << 20;

/// While the table is at its ceiling, a refused link forces a collection only on the first refusal and then once
/// every this many refusals, counted since the last collection the tables triggered themselves: each collection scans
/// every held cell, so retrying on every OSC 8 would make a hostile stream cost a full scan per sequence. Links that
/// still get in between refusals do not reset the count, so at most one forced collection runs per `RETRY_EVERY`
/// refusals whatever the stream interleaves.
///
/// Worst case in ordinary use: once rows holding links are cleared, new links come back at the next forced
/// collection, at most `RETRY_EVERY` refused OSC 8s later (sooner if the styles' own trigger collects first).
const RETRY_EVERY: usize = 1024;

/// Why [`Links::intern`] gave no id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The link would take the table past its ceiling.
    Full,
    /// Every 32-bit id is in use.
    OutOfIds,
}

/// The links of one terminal, interned: equal links (same id and URI) share an id.
///
/// A collection (see [`Links::collect`]) frees the links no style refers to, and their ids are reused afterwards.
/// Because a URI can be 4 KiB, the table asks for a collection by the bytes it holds, not only by the count of
/// styles, and refuses a new link past [`MAX_HELD_BYTES`]. There is no cap on the count of links.
#[derive(Debug)]
pub(crate) struct Links {
    slots: Vec<Option<Arc<Link>>>,
    index: BTreeMap<Shared, LinkId>,
    /// Unused ids below `slots.len()`, descending, so `pop` yields the lowest.
    free: Vec<u32>,
    /// What the held links cost, by [`cost`].
    held: usize,
    collect_at: usize,
    /// The most `held` may reach.
    ceiling: usize,
    /// Links refused for the ceiling since the last collection the tables triggered themselves.
    refused: usize,
    /// How many retries [`Links::take_retry`] granted: the forced collections.
    #[cfg(test)]
    retries: usize,
    /// One bit per slot; reused by every collection.
    marks: Vec<u64>,
}

impl Links {
    /// An empty table.
    pub(crate) fn new() -> Self {
        Self::with_ceiling(MAX_HELD_BYTES)
    }

    /// An empty table that holds at most `ceiling` bytes of links.
    pub(crate) fn with_ceiling(ceiling: usize) -> Self {
        Self {
            slots: Vec::new(),
            index: BTreeMap::new(),
            free: Vec::new(),
            held: 0,
            collect_at: COLLECT_FLOOR_BYTES,
            ceiling,
            refused: 0,
            #[cfg(test)]
            retries: 0,
            marks: Vec::new(),
        }
    }

    /// The id of the link `id` and `uri` name: its existing id (found without allocating), else the lowest free id,
    /// else a new one.
    ///
    /// # Errors
    ///
    /// [`Refused::Full`] when a new link would take the table past its ceiling, [`Refused::OutOfIds`] when every
    /// 32-bit id is in use.
    pub(crate) fn intern(&mut self, id: Option<&[u8]>, uri: &str) -> Result<LinkId, Refused> {
        if let Some(&found) = self.index.get(&(id, uri) as &dyn LinkKey) {
            return Ok(found);
        }
        let cost = cost(uri.len() + id.map_or(0, <[u8]>::len));
        if self.held.saturating_add(cost) > self.ceiling {
            self.refused = self.refused.saturating_add(1);
            return Err(Refused::Full);
        }
        let slot = if let Some(slot) = self.free.pop() {
            slot
        } else {
            let next = u32::try_from(self.slots.len()).map_err(|_| Refused::OutOfIds)?;
            self.slots.push(None);
            next
        };
        let link = Arc::new(Link {
            id: id.map(Box::from),
            uri: Box::from(uri),
        });
        self.held += cost;
        self.slots[slot as usize] = Some(Arc::clone(&link));
        let found = LinkId(slot);
        self.index.insert(Shared(link), found);
        Ok(found)
    }

    /// Whether a link refused for the ceiling should force a collection and try again: on the first refusal since the
    /// count was last reset, then once every [`RETRY_EVERY`] refusals. Successful interning never resets the count.
    pub(crate) fn take_retry(&mut self) -> bool {
        let due = self.refused % RETRY_EVERY == 1;
        #[cfg(test)]
        if due {
            self.retries += 1;
        }
        due
    }

    /// Restarts the refusal count, after a collection the tables triggered themselves (already paid for by their
    /// growth). A forced collection must not call this, or a stream could force one on every refusal.
    pub(crate) fn reset_refusals(&mut self) {
        self.refused = 0;
    }

    /// How many forced collections [`Links::take_retry`] granted.
    #[cfg(test)]
    pub(crate) fn retries(&self) -> usize {
        self.retries
    }

    /// The link with this id; `None` for an unknown or freed id.
    pub(crate) fn get(&self, id: LinkId) -> Option<&Link> {
        self.slots.get(usize::try_from(id.0).ok()?)?.as_deref()
    }

    /// How many links the table holds.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.index.len()
    }

    /// Whether the table holds more than twice the bytes it held after the last collection (and past the floor).
    pub(crate) fn wants_collect(&self) -> bool {
        self.held > self.collect_at
    }

    /// Frees every link except those `live` yields; ids past the table are ignored.
    ///
    /// Freed ids are reused by later interning. The next collection is due at twice the bytes still held, never
    /// below [`COLLECT_FLOOR_BYTES`].
    pub(crate) fn collect(&mut self, live: impl IntoIterator<Item = LinkId>) {
        let slots = self.slots.len();
        self.marks.clear();
        self.marks.resize(slots.div_ceil(64), 0);
        for id in live {
            match usize::try_from(id.0) {
                Ok(id) if id < slots => self.marks[id / 64] |= 1 << (id % 64),
                _ => {}
            }
        }
        let marked = |marks: &[u64], id: usize| marks[id / 64] & (1 << (id % 64)) != 0;
        for id in 0..slots {
            if marked(&self.marks, id) {
                continue;
            }
            if let Some(link) = self.slots[id].take() {
                let (link_id, uri) = link.key();
                self.held -= cost(uri.len() + link_id.map_or(0, <[u8]>::len));
                self.index.remove(&(link_id, uri) as &dyn LinkKey);
            }
        }
        let used = (0..slots)
            .rev()
            .find(|&id| marked(&self.marks, id))
            .map_or(0, |id| id + 1);
        self.slots.truncate(used);
        let mut free = std::mem::take(&mut self.free);
        free.clear();
        free.extend(
            (0..used)
                .rev()
                .filter(|&id| !marked(&self.marks, id))
                .filter_map(|id| u32::try_from(id).ok()),
        );
        self.free = free;
        if self.slots.capacity() > 4 * self.slots.len().max(16) {
            self.slots.shrink_to_fit();
        }
        self.collect_at = COLLECT_FLOOR_BYTES.max(2 * self.held);
    }
}

#[cfg(test)]
mod tests;
