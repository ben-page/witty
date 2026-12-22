//! Coordinate selectors address live grid cells, not a user's scrolled-back viewport.
//! Only source selectors can name a virtual placement.
use super::{Command, Ctx, ImagePlacement};
use std::collections::HashSet;

impl Command {
    fn intersects(
        &self,
        at: [i64; 2],
        rect: ImagePlacement,
        size: [i64; 2],
        cursor: [i64; 2],
    ) -> bool {
        let [x, y] = at;
        let right = x.saturating_add(rect.cols.into());
        let bottom = y.saturating_add(rect.rows.into());
        let col = i64::from(self.crop[0]) - 1;
        let row = i64::from(self.crop[1]) - 1;
        let cell = (x..right).contains(&col) && (y..bottom).contains(&row);
        match self.delete.to_ascii_lowercase() {
            0 | b'a' => x < size[0] && right > 0 && y < size[1] && bottom > 0,
            b'c' => (x..right).contains(&cursor[0]) && (y..bottom).contains(&cursor[1]),
            b'p' => col >= 0 && row >= 0 && cell,
            b'q' => col >= 0 && row >= 0 && cell && self.z == rect.z,
            b'x' => col >= 0 && (x..right).contains(&col),
            b'y' => row >= 0 && (y..bottom).contains(&row),
            b'z' => self.z == rect.z,
            _ => false,
        }
    }

    pub(super) fn delete(&self, ctx: &mut Ctx<'_>) {
        let selector = self.delete.to_ascii_lowercase();
        let by_id = matches!(selector, b'i' | b'n' | b'r');
        let origins = if by_id || selector == b'z' {
            std::collections::HashMap::new()
        } else {
            ctx.state.graphics.origins(ctx.state, 0, false)
        };
        let screens = &ctx.state.screens;
        let size = screens.active().grid.size();
        let size = [size.cols().into(), size.rows().into()];
        let cursor = screens.active().cursor;
        let cursor = [cursor.col().into(), cursor.row().into()];
        let g = &mut ctx.state.graphics;
        let mut targets = HashSet::new();
        if selector == b'z' {
            // A child can have no origin until its virtual parent has a placeholder.
            // Parent IDs are always named, including for anonymous children.
            targets.extend(g.named.iter().filter_map(|(&(screen, _), &source)| {
                (screen == screens.kind()).then_some(source)
            }));
        } else if by_id {
            for (&(screen, id), &generation) in &g.named {
                if screen != screens.kind() {
                    continue;
                }
                let selected = match selector {
                    b'i' => self.number == 0 && id == self.id,
                    b'n' => self.number != 0 && id == self.id,
                    _ => (self.crop[0]..=self.crop[1]).contains(&id),
                };
                if selected {
                    targets.insert(generation);
                }
            }
        }
        let single = selector != b'r' && self.placement != 0;
        let matches_id = |src: u64, number: u64| {
            targets.contains(&src) && (!single || number == u64::from(self.placement))
        };
        let mut expired = HashSet::new();
        if by_id && !single {
            expired.extend(targets.iter().copied());
        }
        let mut keep = |rect: ImagePlacement, number: u64, hit: bool| {
            let hit = if by_id {
                matches_id(rect.source, number)
            } else {
                hit
            };
            if hit {
                expired.insert(rect.source);
            }
            !hit
        };
        g.placements.retain(|p| {
            keep(
                p.rect,
                p.number,
                screens.locate(p.at).is_some_and(|pt| {
                    p.mask.any(p.rect, [pt.col.into(), pt.row], |at, rect| {
                        self.intersects(at, rect, size, cursor)
                    })
                }),
            )
        });
        if by_id {
            g.virtuals
                .retain(|&(_, number), rect| keep(*rect, number, false));
        }
        g.retain_relative(|p| {
            keep(
                p.rect,
                p.number,
                if selector == b'z' {
                    targets.contains(&p.parent.0) && self.z == p.rect.z
                } else {
                    p.position(&origins).is_some_and(|at| {
                        p.mask.any(p.rect, at, |pos, rect| {
                            self.intersects(pos, rect, size, cursor)
                        })
                    })
                },
            )
        });
        if self.delete.is_ascii_uppercase() {
            g.free_unused(expired);
        }
        g.collect(screens);
        ctx.screen().grid.mark_all();
    }
}
