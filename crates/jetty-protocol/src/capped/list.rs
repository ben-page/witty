//! The capped list, [`WireVec`].

use std::fmt;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};

use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{refusal, too_large};
use crate::CapError;

/// Most bytes a decoding list reserves before it has read its elements (as serde's own cautious preallocation).
const MAX_PREALLOC_BYTES: usize = 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// The elements the last list decoded on this thread reserved before reading any (`None` when it was refused
    /// first): what the tests check no claim sizes.
    pub(crate) static RESERVED: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// A list of at most `MAX` elements.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct WireVec<T, const MAX: usize>(Vec<T>);

impl<T, const MAX: usize> WireVec<T, MAX> {
    /// The first `MAX` elements of `v`.
    #[must_use]
    pub fn cut(mut v: Vec<T>) -> Self {
        v.truncate(MAX);
        Self(v)
    }

    /// `v` whole.
    ///
    /// # Errors
    /// [`CapError::TooLarge`] when `v` holds more than `MAX` elements.
    pub fn try_new(v: Vec<T>) -> Result<Self, CapError> {
        if v.len() > MAX {
            return Err(too_large("list", MAX, v.len()));
        }
        Ok(Self(v))
    }

    /// Appends `x`.
    ///
    /// # Errors
    /// [`CapError::TooLarge`] when the list already holds `MAX` elements; it is left unchanged.
    pub fn try_push(&mut self, x: T) -> Result<(), CapError> {
        if self.0.len() >= MAX {
            return Err(too_large("list", MAX, MAX + 1));
        }
        self.0.push(x);
        Ok(())
    }

    /// Removes and returns the element at `index`, as [`Vec::remove`].
    ///
    /// # Panics
    /// When `index` is out of bounds.
    pub fn remove(&mut self, index: usize) -> T {
        self.0.remove(index)
    }

    /// Keeps the elements `keep` accepts, as [`Vec::retain`].
    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) {
        self.0.retain(keep);
    }

    /// Keeps the first `len` elements, as [`Vec::truncate`].
    pub fn truncate(&mut self, len: usize) {
        self.0.truncate(len);
    }

    /// The elements.
    #[must_use]
    pub fn as_slice(&self) -> &[T] {
        &self.0
    }

    /// The elements, owned.
    #[must_use]
    pub fn into_vec(self) -> Vec<T> {
        self.0
    }
}

impl<T, const MAX: usize> Default for WireVec<T, MAX> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T, const N: usize, const MAX: usize> From<[T; N]> for WireVec<T, MAX> {
    /// An array that fits (checked when it compiles).
    fn from(a: [T; N]) -> Self {
        const { assert!(N <= MAX, "an array longer than the list's cap") };
        Self(Vec::from(a))
    }
}

impl<T, const MAX: usize> From<WireVec<T, MAX>> for Vec<T> {
    fn from(v: WireVec<T, MAX>) -> Self {
        v.0
    }
}

impl<T, const MAX: usize> Deref for WireVec<T, MAX> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.0
    }
}

/// Elements may change in place; the length cannot.
impl<T, const MAX: usize> DerefMut for WireVec<T, MAX> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

impl<T, const MAX: usize> AsRef<[T]> for WireVec<T, MAX> {
    fn as_ref(&self) -> &[T] {
        &self.0
    }
}

impl<T, const MAX: usize> IntoIterator for WireVec<T, MAX> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a, T, const MAX: usize> IntoIterator for &'a WireVec<T, MAX> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a, T, const MAX: usize> IntoIterator for &'a mut WireVec<T, MAX> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl<T: fmt::Debug, const MAX: usize> fmt::Debug for WireVec<T, MAX> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl<T: PartialEq, const MAX: usize> PartialEq<Vec<T>> for WireVec<T, MAX> {
    fn eq(&self, other: &Vec<T>) -> bool {
        self.0 == *other
    }
}

impl<T: PartialEq, const MAX: usize> PartialEq<[T]> for WireVec<T, MAX> {
    fn eq(&self, other: &[T]) -> bool {
        self.0 == other
    }
}

impl<T: PartialEq, const N: usize, const MAX: usize> PartialEq<[T; N]> for WireVec<T, MAX> {
    fn eq(&self, other: &[T; N]) -> bool {
        self.0 == other
    }
}

impl<T: Serialize, const MAX: usize> Serialize for WireVec<T, MAX> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(&self.0)
    }
}

struct ListVisitor<T, const MAX: usize>(PhantomData<T>);

impl<'de, T: Deserialize<'de>, const MAX: usize> Visitor<'de> for ListVisitor<T, MAX> {
    type Value = WireVec<T, MAX>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a list of at most {MAX} elements")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        // postcard gives no hint when the claimed length is over the bytes left; then the count below stops it: a
        // refusal at element `MAX + 1` when the frame holds that many, else the frame ends first (malformed).
        let hint = seq.size_hint().unwrap_or(0);
        if hint > MAX {
            return Err(refusal(too_large("list", MAX, hint)));
        }
        let room = MAX_PREALLOC_BYTES / size_of::<T>().max(1);
        let reserve = hint.min(room);
        #[cfg(test)]
        RESERVED.set(Some(reserve));
        let mut v = Vec::with_capacity(reserve);
        while let Some(x) = seq.next_element()? {
            if v.len() == MAX {
                return Err(refusal(too_large("list", MAX, MAX + 1)));
            }
            v.push(x);
        }
        Ok(WireVec(v))
    }
}

impl<'de, T: Deserialize<'de>, const MAX: usize> Deserialize<'de> for WireVec<T, MAX> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_seq(ListVisitor::<T, MAX>(PhantomData))
    }
}
