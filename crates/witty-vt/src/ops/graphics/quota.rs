//! Check net placement growth and the source budget before retiring anything.
//! History, virtual templates and relative children all keep their sources alive.
use super::{
    Graphics, HashSet, MAX_PLACEMENTS, MAX_SOURCE, MAX_SOURCES, MAX_TOTAL, ScreenKind, TOO_BIG,
};

impl Graphics {
    pub(super) fn room_for_placement(
        &self,
        source: Option<u64>,
        number: u32,
        replacing_source: bool,
    ) -> bool {
        if self.count() < MAX_PLACEMENTS {
            return true;
        }
        let Some(id) = source else {
            return false;
        };
        if !replacing_source && number == 0 {
            return false;
        }
        let replaces =
            |src: u64, key: u64| src == id && (replacing_source || key == u64::from(number));
        self.placements
            .iter()
            .any(|p| replaces(p.rect.source, p.number))
            || self.virtuals.keys().any(|&(src, key)| replaces(src, key))
            || self
                .relative
                .iter()
                .any(|p| replaces(p.rect.source, p.number))
    }

    fn oldest_unused(&self, screen: ScreenKind) -> Option<u64> {
        let mut unused: HashSet<_> = self
            .named
            .iter()
            .filter(|((kind, _), _)| *kind == screen)
            .map(|(_, &id)| id)
            .collect();
        self.exclude_placed(&mut unused);
        unused.into_iter().min()
    }

    pub(super) fn exclude_placed(&self, ids: &mut HashSet<u64>) {
        for p in &self.placements {
            ids.remove(&p.rect.source);
        }
        for p in &self.relative {
            ids.remove(&p.rect.source);
        }
        for &(src, _) in self.virtuals.keys() {
            ids.remove(&src);
        }
    }

    /// The count limit allows recycling one unplaced image on this screen.
    /// It never relaxes the byte limits for a transfer, including its prefix.
    pub(super) fn retire_for_source(
        &mut self,
        screen: ScreenKind,
        old: Option<u64>,
        len: usize,
    ) -> Result<(), &'static str> {
        let replaced = old
            .and_then(|id| self.sources.get(&id))
            .map_or(0, super::ImageSource::charge);
        if len > MAX_SOURCE || self.retained_bytes() - replaced + len > MAX_TOTAL {
            return Err(TOO_BIG);
        }
        if let Some(id) = old {
            self.remove(id);
        } else if self.sources.len() >= MAX_SOURCES {
            let id = self.oldest_unused(screen).ok_or(TOO_BIG)?;
            self.remove(id);
        }
        Ok(())
    }
}
