//! Reads arguments against the table of a client's options, as `getopt_long` and its relatives do.

use std::iter::Peekable;
use std::slice::Iter;

/// What follows an option.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Takes {
    Nothing,
    /// No value either, but what is attached to it is handed over as well as read as more options: it can be one that the
    /// user thought it takes.
    Alone,
    /// A value, attached or as the next argument.
    Value,
    /// A value only when it is attached.
    Attached,
    /// A value, attached or as the next argument unless that is an option.
    Maybe,
    /// Values up to the next option.
    Many,
}

/// An option: its letter if it has one, its long name, and what follows it. An option with only a letter has a name
/// here as well.
pub(super) struct Opt(pub Option<char>, pub &'static str, pub Takes);

/// One thing on a command line.
pub(super) enum Arg<'a> {
    /// A known option, by its long name, and its value.
    Option(&'static str, Option<&'a str>),
    /// An argument that is no option.
    Word(&'a str),
    /// An option the table doesn't have, so the next argument may be its value.
    Unknown,
}

/// Finds an option of a table by its long name.
type Find = fn(&'static [Opt], &str) -> Option<(&'static str, Takes)>;

/// The option with this long name, which may be cut short where that leaves no doubt. Of several that start so, it is
/// the one that all the others start with.
pub(super) fn by_name(table: &'static [Opt], name: &str) -> Option<(&'static str, Takes)> {
    let starts = || table.iter().filter(|opt| opt.1.starts_with(name));
    let Opt(_, shortest, takes) = starts().min_by_key(|opt| opt.1.len())?;
    let sure = starts().all(|opt| opt.1.starts_with(shortest));
    sure.then_some((*shortest, *takes))
}

/// The arguments of one command line.
pub(super) struct Args<'a> {
    table: &'static [Opt],
    /// Finds a long name.
    find: Find,
    rest: Peekable<Iter<'a, String>>,
    /// The letters still to read of an argument such as `-Xqh`.
    letters: &'a str,
    /// `--` has ended the options.
    only_words: bool,
}

impl<'a> Args<'a> {
    pub(super) fn new(table: &'static [Opt], find: Find, args: &'a [String]) -> Self {
        Self {
            table,
            find,
            rest: args.iter().peekable(),
            letters: "",
            only_words: false,
        }
    }

    /// The value of an option, given what is `attached` to it.
    fn value(&mut self, takes: Takes, attached: Option<&'a str>) -> Option<&'a str> {
        let follows = |arg: &&String| !arg.starts_with('-');
        let next = match takes {
            Takes::Nothing => return None,
            Takes::Alone | Takes::Attached => return attached,
            _ if attached.is_some() => None,
            Takes::Value | Takes::Many => self.rest.next(),
            Takes::Maybe => self.rest.next_if(follows),
        };
        if takes == Takes::Many {
            while self.rest.next_if(follows).is_some() {}
        }
        attached.or(next.map(String::as_str))
    }

    /// The option of the first of the `letters`.
    fn letter(&mut self) -> Option<Arg<'a>> {
        let letter = self.letters.chars().next()?;
        let after = &self.letters[letter.len_utf8()..];
        self.letters = "";
        let Some(Opt(_, name, takes)) = self.table.iter().find(|opt| opt.0 == Some(letter)) else {
            return Some(Arg::Unknown);
        };
        if matches!(takes, Takes::Nothing | Takes::Alone) {
            self.letters = after;
        }
        let attached = (!after.is_empty()).then_some(after);
        Some(Arg::Option(name, self.value(*takes, attached)))
    }
}

impl<'a> Iterator for Args<'a> {
    type Item = Arg<'a>;

    fn next(&mut self) -> Option<Arg<'a>> {
        if let Some(option) = self.letter() {
            return Some(option);
        }
        let arg = self.rest.next()?;
        let option = arg
            .strip_prefix('-')
            .filter(|option| !self.only_words && !option.is_empty());
        let Some(option) = option else {
            return Some(Arg::Word(arg));
        };
        let Some(long) = option.strip_prefix('-') else {
            self.letters = option;
            return self.letter();
        };
        if long.is_empty() {
            self.only_words = true;
            return self.next();
        }
        let (name, attached) = match long.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (long, None),
        };
        Some(match (self.find)(self.table, name) {
            Some((name, takes)) => Arg::Option(name, self.value(takes, attached)),
            None => Arg::Unknown,
        })
    }
}
