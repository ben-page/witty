//! A parent is a placement of a particular source generation. Replacing a placement
//! moves its children. Replacing the source retires the whole tree.
use super::{Graphics, HashMap, HashSet, ImagePlacement, ScreenKind, placeholders};
use crate::state::State;

type Key = (u64, u64);
pub(super) type Origins = HashMap<Key, [i64; 2]>;
const DEPTH: usize = 8;
const CYCLE: &str = "ECYCLE:cyclic placement";
const MISSING: &str = "ENOPARENT:unknown placement";
const DEEP: &str = "ETOODEEP:placement depth exceeded";

#[derive(Debug)]
pub(super) struct Relative {
    pub rect: ImagePlacement,
    pub number: u64,
    pub parent: Key,
    pub delta: [i32; 2],
    pub mask: super::mask::Mask,
}

impl Relative {
    pub fn position(&self, origins: &Origins) -> Option<[i64; 2]> {
        let [x, y] = *origins.get(&self.parent)?;
        Some([
            x.saturating_add(self.delta[0].into()),
            y.saturating_add(self.delta[1].into()),
        ])
    }
}

impl Graphics {
    pub(super) fn count(&self) -> usize {
        self.placements
            .iter()
            .map(|p| p.mask.count())
            .sum::<usize>()
            + self.virtuals.len()
            + self.relative.iter().map(|p| p.mask.count()).sum::<usize>()
    }

    /// Unnamed placements are distinct. Give them a number outside the client's
    /// u32 namespace so a child chosen with P alone stays attached to that one.
    pub(super) fn placement_key(&mut self, source: u64, number: u32) -> u64 {
        if number == 0 {
            self.anonymous = self.anonymous.max(u32::MAX.into()).saturating_add(1);
            return self.anonymous;
        }
        let key = (source, u64::from(number));
        self.placements.retain(|p| (p.rect.source, p.number) != key);
        self.virtuals.remove(&key);
        self.relative.retain(|p| (p.rect.source, p.number) != key);
        key.1
    }

    /// Resolve on the active screen before mutating the existing image. Check both the
    /// ancestors and descendants, since reparenting can make a whole subtree too deep.
    pub(super) fn parent(
        &self,
        screen: ScreenKind,
        requested: (u32, u32),
        child: (u32, u32),
        replace: bool,
    ) -> Result<Key, &'static str> {
        let source = *self.named.get(&(screen, requested.0)).ok_or(MISSING)?;
        let number = if requested.1 == 0 {
            self.placements
                .iter()
                .find(|p| p.rect.source == source)
                .map(|p| p.number)
                .or_else(|| {
                    self.virtuals
                        .range((source, 0)..=(source, u64::MAX))
                        .next()
                        .map(|(k, _)| k.1)
                })
                .or_else(|| {
                    self.relative
                        .iter()
                        .find(|p| p.rect.source == source)
                        .map(|p| p.number)
                })
                .ok_or(MISSING)?
        } else {
            requested.1.into()
        };
        let parent = (source, number);
        let old = self.named.get(&(screen, child.0)).copied();
        let replacing = old
            .map(|id| (id, u64::from(child.1)))
            .filter(|_| child.1 != 0);
        let edges: HashMap<_, _> = self
            .relative
            .iter()
            .map(|p| ((p.rect.source, p.number), p.parent))
            .collect();
        let mut key = parent;
        let mut depth = 1;
        loop {
            if Some(key) == replacing || (replace && Some(key.0) == old) {
                return Err(CYCLE);
            }
            if depth > DEPTH + 1 {
                return Err(CYCLE);
            }
            if let Some(up) = edges.get(&key) {
                key = *up;
                depth += 1;
            } else {
                if !self.virtuals.contains_key(&key)
                    && !self
                        .placements
                        .iter()
                        .any(|p| (p.rect.source, p.number) == key)
                {
                    return Err(MISSING);
                }
                break;
            }
        }
        if depth > DEPTH {
            return Err(DEEP);
        }
        if let Some(existing) = replacing
            && !replace
        {
            for p in &self.relative {
                let mut current = p.parent;
                for n in 1..=DEPTH {
                    if current == existing {
                        if depth + n > DEPTH {
                            return Err(DEEP);
                        }
                        break;
                    }
                    let Some(up) = edges.get(&current) else {
                        break;
                    };
                    current = *up;
                }
            }
        }
        Ok(parent)
    }

    /// Compute coordinates in the displayed viewport or live grid. Signed offsets can
    /// move a child into view even if the parent rectangle is clipped away entirely.
    pub(super) fn origins(&self, state: &State, scroll: i64, viewport: bool) -> Origins {
        let mut origins = Origins::new();
        if self.relative.is_empty() {
            return origins;
        }
        placeholders::origins(state, viewport, &mut origins);
        self.resolve_origins(&state.screens, scroll, &mut origins);
        origins
    }

    pub(super) fn resolve_origins(
        &self,
        screens: &super::Screens,
        scroll: i64,
        origins: &mut Origins,
    ) {
        for p in &self.placements {
            if let Some((pt, false)) = screens.locate_past(p.at) {
                origins.insert(
                    (p.rect.source, p.number),
                    [pt.col.into(), pt.row.saturating_add(scroll)],
                );
            }
        }
        for _ in 0..DEPTH {
            let before = origins.len();
            for p in &self.relative {
                if let Some(at) = p.position(origins) {
                    origins.insert((p.rect.source, p.number), at);
                }
            }
            if before == origins.len() {
                break;
            }
        }
    }

    /// When one erase touches both a parent and its children, remember their
    /// links until the surviving roots are known. A direct child deletion alone
    /// can still leave its pixels available for a future put.
    pub(super) fn retain_relative(&mut self, mut keep: impl FnMut(&mut Relative) -> bool) {
        let mut removed = Vec::new();
        self.relative.retain_mut(|p| {
            if keep(p) {
                return true;
            }
            removed.push((p.parent, p.rect.source));
            false
        });
        if !removed.is_empty() {
            self.prune(&removed);
        }
    }

    /// Remove descendants with no surviving parent. A child's data is owned by the
    /// group unless another placement uses it. Never release unrelated transmissions.
    pub(super) fn prune(&mut self, removed: &[(Key, u64)]) {
        if self.relative.is_empty() && removed.is_empty() {
            return;
        }
        let mut alive: HashSet<_> = self.virtuals.keys().copied().collect();
        alive.extend(self.placements.iter().map(|p| (p.rect.source, p.number)));
        for _ in 0..DEPTH {
            let before = alive.len();
            for p in &self.relative {
                if alive.contains(&p.parent) {
                    alive.insert((p.rect.source, p.number));
                }
            }
            if before == alive.len() {
                break;
            }
        }
        let mut expired = HashSet::new();
        for &(parent, id) in removed {
            if !alive.contains(&parent) {
                expired.insert(id);
            }
        }
        self.relative.retain(|p| {
            if alive.contains(&p.parent) {
                return true;
            }
            expired.insert(p.rect.source);
            false
        });
        self.free_unused(expired);
    }

    pub(super) fn free_unused(&mut self, mut expired: HashSet<u64>) {
        if expired.is_empty() {
            return;
        }
        self.exclude_placed(&mut expired);
        self.named.retain(|_, src| !expired.contains(src));
    }
}
