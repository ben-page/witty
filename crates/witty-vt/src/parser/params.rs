//! CSI parameters: up to [`MAX_PARAMS`] values, grouped into parameters and sub-parameters.

use std::iter::FusedIterator;

use crate::encode::push_decimal;

/// Values, parameters and sub-parameters together; later ones are dropped.
pub(crate) const MAX_PARAMS: usize = 32;

/// Each value saturates here.
const MAX_VALUE: u16 = u16::MAX;

/// Where the value being read lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    /// No value is being read.
    Closed,
    /// The last stored value is being read.
    Stored,
    /// The value is being read but did not fit, so its digits are ignored.
    Dropped,
}

/// The parameters of one control sequence.
///
/// Built by the parser with [`digit`](Self::digit), [`separator`](Self::separator),
/// [`sub_separator`](Self::sub_separator) and [`finish`](Self::finish); read through [`get`](Self::get),
/// [`value`](Self::value) and [`iter`](Self::iter).
#[derive(Clone, Debug)]
pub(crate) struct Params {
    values: [u16; MAX_PARAMS],
    /// Bit `i` is set when value `i` begins a parameter (not a sub-parameter).
    starts: u32,
    /// Bit `i` is set when value `i` was written, if only as `0`; an omitted one is stored as 0.
    given: u32,
    len: u8,
    open: Open,
    /// Whether the next value begins a parameter.
    next_starts: bool,
    /// A separator ended the input so far, so a final empty value is owed.
    dangling: bool,
}

impl Params {
    #[must_use]
    pub(crate) const fn new() -> Self {
        Self {
            values: [0; MAX_PARAMS],
            starts: 0,
            given: 0,
            len: 0,
            open: Open::Closed,
            next_starts: true,
            dangling: false,
        }
    }

    /// Forgets everything, ready for the next sequence.
    pub(crate) const fn clear(&mut self) {
        *self = Self::new();
    }

    /// Appends a decimal digit to the value being read, starting one if needed.
    pub(crate) fn digit(&mut self, digit: u8) {
        if self.open == Open::Closed {
            self.open_value();
        }
        if self.open == Open::Stored {
            self.given |= 1 << (self.len - 1);
            let slot = &mut self.values[usize::from(self.len) - 1];
            let next = u32::from(*slot) * 10 + u32::from(digit);
            *slot = u16::try_from(next).unwrap_or(MAX_VALUE);
        }
    }

    /// Ends the current parameter (`;`).
    pub(crate) fn separator(&mut self) {
        self.end_value(true);
    }

    /// Ends the current value within a parameter (`:`).
    pub(crate) fn sub_separator(&mut self) {
        self.end_value(false);
    }

    /// Ends the sequence: a trailing separator owes one more empty value.
    pub(crate) fn finish(&mut self) {
        if self.dangling {
            self.open_value();
        }
        self.open = Open::Closed;
        self.dangling = false;
    }

    /// The number of parameters; `CSI r` has 0, `CSI ;5r` has 2.
    #[must_use]
    pub(crate) const fn len(&self) -> usize {
        self.starts.count_ones() as usize
    }

    #[must_use]
    pub(crate) const fn is_empty(&self) -> bool {
        self.starts == 0
    }

    /// Parameter `i` with its sub-parameters: `38:2::1:2:3` is `[38, 2, 0, 1, 2, 3]`.
    #[must_use]
    pub(crate) fn get(&self, i: usize) -> Option<&[u16]> {
        self.param(i).map(|param| param.values)
    }

    /// Parameter `i` with its sub-parameters, and whether it was written.
    fn param(&self, i: usize) -> Option<Param<'_>> {
        if i >= self.len() {
            return None;
        }
        let begin = nth_set_bit(self.starts, i);
        let end = if i + 1 < self.len() {
            nth_set_bit(self.starts, i + 1)
        } else {
            usize::from(self.len)
        };
        Some(Param {
            values: &self.values[begin..end],
            given: self.given & (1 << begin) != 0,
        })
    }

    /// The first value of parameter `i`; 0 if it is missing or empty.
    #[must_use]
    pub(crate) fn value(&self, i: usize) -> u16 {
        self.get(i).map_or(0, |parameter| parameter[0])
    }

    /// [`value`](Self::value), or `default` when that is 0.
    #[must_use]
    pub(crate) fn value_or(&self, i: usize, default: u16) -> u16 {
        match self.value(i) {
            0 => default,
            v => v,
        }
    }

    /// Every parameter with its sub-parameters.
    pub(crate) fn iter(&self) -> impl FusedIterator<Item = Param<'_>> {
        (0..self.len()).filter_map(|i| self.param(i))
    }

    /// Appends the parameter bytes that, read into fresh parameters, leave them in this state: each value in decimal
    /// (a saturated one as 65535, which saturates the same; an omitted one as nothing), `;` before a parameter and
    /// `:` before a sub-parameter; then the separator that ended the input if no value has started since, or that
    /// separator and a digit if the value started since did not fit. Finished parameters write their values alone,
    /// which finish the same.
    pub(crate) fn pending_bytes(&self, out: &mut Vec<u8>) {
        for (i, &value) in self.values[..usize::from(self.len)].iter().enumerate() {
            if i > 0 {
                out.push(separator_byte(self.starts & (1 << i) != 0));
            }
            if self.given & (1 << i) != 0 {
                push_decimal(out, u32::from(value));
            }
        }
        match self.open {
            Open::Closed if self.dangling => out.push(separator_byte(self.next_starts)),
            Open::Stored | Open::Closed => {}
            Open::Dropped => out.extend_from_slice(&[separator_byte(self.next_starts), b'0']),
        }
    }

    fn end_value(&mut self, ends_parameter: bool) {
        if self.open == Open::Closed {
            self.open_value();
        }
        self.open = Open::Closed;
        self.next_starts = ends_parameter;
        self.dangling = true;
    }

    /// Starts a value, stored if there is room.
    fn open_value(&mut self) {
        self.dangling = false;
        if usize::from(self.len) == MAX_PARAMS {
            self.open = Open::Dropped;
        } else {
            if self.next_starts {
                self.starts |= 1 << self.len;
            }
            self.len += 1;
            self.open = Open::Stored;
        }
    }
}

impl Default for Params {
    fn default() -> Self {
        Self::new()
    }
}

/// One parameter with its sub-parameters.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Param<'p> {
    values: &'p [u16],
    given: bool,
}

impl<'p> Param<'p> {
    /// A parameter that was written, with these sub-parameters.
    #[cfg(test)]
    pub(crate) const fn written(values: &'p [u16]) -> Self {
        Self {
            values,
            given: true,
        }
    }

    /// The parameter and its sub-parameters, an omitted one as 0.
    #[must_use]
    pub(crate) const fn values(self) -> &'p [u16] {
        self.values
    }

    /// The parameter without its sub-parameters; `None` when it is omitted, as the second one of `5;;1` is.
    #[must_use]
    pub(crate) fn given(self) -> Option<u16> {
        self.values.first().copied().filter(|_| self.given)
    }
}

/// `;`, which ends a parameter, or `:`, which ends a sub-parameter.
const fn separator_byte(ends_parameter: bool) -> u8 {
    if ends_parameter { b';' } else { b':' }
}

/// The index of the `n`th (0-based) set bit; the caller guarantees it exists.
fn nth_set_bit(mut bits: u32, n: usize) -> usize {
    for _ in 0..n {
        bits &= bits - 1;
    }
    bits.trailing_zeros() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads `text` into parameters without finishing them, as a sequence still being read holds them.
    fn read(text: &[u8]) -> Params {
        let mut params = Params::new();
        for &byte in text {
            match byte {
                b'0'..=b'9' => params.digit(byte - b'0'),
                b';' => params.separator(),
                b':' => params.sub_separator(),
                _ => unreachable!("not a parameter byte"),
            }
        }
        params
    }

    fn parse(text: &str) -> Params {
        let mut params = read(text.as_bytes());
        params.finish();
        params
    }

    #[test]
    fn empty_and_missing_values() {
        assert_eq!(parse("").len(), 0);
        assert!(parse("").is_empty());
        let params = parse(";5");
        assert_eq!(params.len(), 2);
        assert_eq!(params.value(0), 0);
        assert_eq!(params.value(1), 5);
        assert_eq!(params.value_or(0, 1), 1);
        assert_eq!(params.value(9), 0);
    }

    #[test]
    fn trailing_separator_adds_an_empty_parameter() {
        assert_eq!(parse("5;").len(), 2);
        assert_eq!(parse(";").len(), 2);
    }

    #[test]
    fn colons_make_sub_parameters() {
        let params = parse("38:2::1:2:3;1");
        assert_eq!(params.len(), 2);
        assert_eq!(params.get(0), Some(&[38, 2, 0, 1, 2, 3][..]));
        assert_eq!(params.get(1), Some(&[1][..]));
        assert_eq!(params.get(2), None);
        assert_eq!(params.iter().count(), 2);
    }

    #[test]
    fn an_omitted_value_is_told_from_a_written_zero() {
        let given = |text: &str| parse(text).iter().map(Param::given).collect::<Vec<_>>();
        assert_eq!(given("48;2;;0;"), [Some(48), Some(2), None, Some(0), None]);
        assert_eq!(given(";1:2;:3;4:"), [None, Some(1), None, Some(4)]);
        // The last values that are kept.
        let last = given(&format!("{}7;8", ";".repeat(31)));
        assert_eq!((last.len(), last[30], last[31]), (32, None, Some(7)));
    }

    #[test]
    fn values_saturate_at_65535() {
        let params = parse(&"9".repeat(38));
        assert_eq!(params.value(0), 65535);
        assert_eq!(parse("65536").value(0), 65535);
    }

    #[test]
    fn values_past_32_are_dropped() {
        let params = parse(&["1"; 33].join(";"));
        assert_eq!(params.len(), 32);
        assert_eq!(parse(&["1"; 32].join(";")).len(), 32);
    }

    #[test]
    fn digits_of_a_dropped_value_do_not_reach_the_last_kept_one() {
        let params = parse(&format!("{}2004", "1;".repeat(32)));
        assert_eq!(params.len(), 32);
        assert_eq!(params.value(31), 1);
    }

    fn pending(params: &Params) -> Vec<u8> {
        let mut out = Vec::new();
        params.pending_bytes(&mut out);
        out
    }

    #[test]
    fn pending_bytes_recreate_parameters_being_read() {
        let full = "1;".repeat(MAX_PARAMS);
        let inputs = [
            String::new(),
            "0".into(),
            "5".into(),
            "5;".into(),
            ";".into(),
            ":".into(),
            ";;".into(),
            "38:2::1:2".into(),
            "38:2::1:".into(),
            "38;2;;0;".into(),
            "48;5;".into(),
            "4:".into(),
            "1;2:3;".into(),
            "99999".into(),
            "65535;7".into(),
            full.clone(),
            format!("{full}5"),
            format!("{full}5:6;7"),
            format!("{full};;"),
            format!("{full}5:"),
            "1:".repeat(MAX_PARAMS + 3),
            ";".repeat(MAX_PARAMS - 1),
            ";".repeat(MAX_PARAMS + 3),
        ];
        for text in inputs {
            let mut params = read(text.as_bytes());
            let mut again = read(&pending(&params));
            // Every field, those `finish` still reads included, and the values beyond `len`.
            assert_eq!(format!("{again:?}"), format!("{params:?}"), "{text}");
            params.finish();
            again.finish();
            assert_eq!(
                format!("{again:?}"),
                format!("{params:?}"),
                "{text}, finished"
            );
            // A DCS header in passthrough holds finished parameters; written again and finished, they read the same
            // (which separator came last is not kept: finished parameters read no more).
            let mut rewritten = read(&pending(&params));
            rewritten.finish();
            let read_back = |p: &Params| format!("{:?}", p.iter().collect::<Vec<_>>());
            assert_eq!(
                read_back(&rewritten),
                read_back(&params),
                "{text}, rewritten"
            );
        }
    }

    #[test]
    fn clear_forgets_everything() {
        let mut params = parse("1;2:3");
        params.clear();
        assert!(params.is_empty());
    }
}
