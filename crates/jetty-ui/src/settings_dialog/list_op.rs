//! The moves a list row offers (up, down, remove). Pure.

/// One move or removal of a row in an editable list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "drawn by the settings dialog in the next task")
)]
pub(crate) enum ListOp {
    /// Move the row at the index one place earlier.
    Up(usize),
    /// Move the row at the index one place later.
    Down(usize),
    /// Remove the row at the index.
    Remove(usize),
}

#[cfg_attr(
    not(test),
    expect(dead_code, reason = "drawn by the settings dialog in the next task")
)]
impl ListOp {
    /// Applies the op to `items`. False, with `items` unchanged, for an index
    /// out of range, `Up(0)` or `Down` of the last row.
    pub(crate) fn apply<T>(self, items: &mut Vec<T>) -> bool {
        match self {
            Self::Up(i) if i > 0 && i < items.len() => items.swap(i - 1, i),
            Self::Down(i) if i + 1 < items.len() => items.swap(i, i + 1),
            Self::Remove(i) if i < items.len() => {
                items.remove(i);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abc() -> Vec<&'static str> {
        vec!["a", "b", "c"]
    }

    #[test]
    fn moves_and_removes() {
        let mut v = abc();
        assert!(ListOp::Up(2).apply(&mut v));
        assert_eq!(v, ["a", "c", "b"]);
        let mut v = abc();
        assert!(ListOp::Down(0).apply(&mut v));
        assert_eq!(v, ["b", "a", "c"]);
        let mut v = abc();
        assert!(ListOp::Remove(1).apply(&mut v));
        assert_eq!(v, ["a", "c"]);
    }

    #[test]
    fn edge_and_out_of_range_ops_do_nothing() {
        for op in [ListOp::Up(0), ListOp::Down(2), ListOp::Remove(3)] {
            let mut v = abc();
            assert!(!op.apply(&mut v), "{op:?}");
            assert_eq!(v, abc(), "{op:?}");
        }
        for op in [ListOp::Up(0), ListOp::Down(0), ListOp::Remove(0)] {
            let mut v: Vec<&str> = Vec::new();
            assert!(!op.apply(&mut v), "{op:?}");
            assert_eq!(v.len(), 0);
        }
    }
}
