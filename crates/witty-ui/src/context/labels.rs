//! What the tabs and the Overview call a repository or a worktree, so that two with the same name are told apart.
//!
//! The rule, for a set of items that each have a name and a folder ([`distinct`]). Items of one name in one folder are
//! the same place (a checkout and the inside of its own `.git`, or a submodule's git folder,
//! `/a/witty/.git/modules/sub`, and a checkout at `/a/witty/sub`): they are not compared with each other and get the
//! same label, so "another" below is one in another folder.
//!
//! 1. A name no other has is the label.
//! 2. Otherwise the label is the end of the item's folder: its last components, as few as no other of that name
//!    ends in. Whole components are compared, so `/b/xwitty` does not end in `witty`.
//! 3. When even the whole folder is the end of another's (`/witty` beside `/work/witty`), the label is the folder with
//!    its leading `/`.
//! 4. A label made by 2 or 3 that is longer than [`MAX_CHARS`] characters is cut to that, its last one `…`. When that
//!    would make any two different labels equal, none is cut.
//!
//! Each item gets the shortest label that works for it, whatever the others need: `w/a/witty`, `b/witty`,
//! `v/a/witty`.
//!
//! A repository's folder is the one its git folder is in, a worktree's is its root ([`Named::repo`],
//! [`Named::worktree`]). What is compared with what:
//!
//! - A tab's accessible label: the focused terminals of all tabs in the window.
//! - A card's header: every repository in the Overview ([`RepoLabels`]), also those of cards that are folded or hidden
//!   by the filter or the search. A repository is one id, so its worktrees are never compared with each other.
//! - A heading inside a card: every worktree of that card's tabs ([`WorktreeLabels`]), hidden terminals' included.
//!
//! A terminal on an ssh host or a database counts for none of them: its folder is not where it works.
//!
//! So filtering, searching and folding never change a label.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use witty_protocol::ContextView;

/// The most characters a label made from a folder has.
const MAX_CHARS: usize = 32;

/// Something to label: its own name, and the folder that tells it from another of that name.
#[derive(Clone, Debug)]
struct Named<'a> {
    name: &'a str,
    /// An absolute path with no `/` at its end (`/` itself aside).
    folder: Cow<'a, str>,
}

/// The folder for a Git common directory. A submodule's Git directory
/// (`/a/witty/.git/modules/sub`) reads as a folder of the parent (`/a/witty/sub`).
pub(crate) fn repo_folder(id: &str) -> Cow<'_, str> {
    let id = without_end_slash(id);
    let folder = match id.strip_suffix("/.git") {
        Some("") => "/",
        Some(parent) => parent,
        None => id,
    };
    if folder.contains("/.git/modules/") {
        Cow::Owned(folder.replace("/.git/modules/", "/"))
    } else {
        Cow::Borrowed(folder)
    }
}

impl<'a> Named<'a> {
    fn repo(c: &'a ContextView) -> Self {
        Self {
            name: &c.repo_name,
            folder: repo_folder(&c.repo),
        }
    }

    /// The worktree of `c`, named after its root's last component; the repository when `c` is in no worktree.
    fn worktree(c: &'a ContextView) -> Self {
        c.worktree.as_deref().map_or_else(
            || Self::repo(c),
            |root| {
                let root = without_end_slash(root);
                Self {
                    name: components_from_end(root).next().unwrap_or(root),
                    folder: Cow::Borrowed(root),
                }
            },
        )
    }
}

/// `path` without the `/`s at its end; the root stays `/`.
fn without_end_slash(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" => "/",
        trimmed => trimmed,
    }
}

/// The components of `path`, the last one first.
fn components_from_end(path: &str) -> impl Iterator<Item = &str> {
    path.rsplit('/').filter(|c| !c.is_empty())
}

/// The label of each of `items`, in their order, by the rule in the module docs.
fn distinct(items: &[Named<'_>]) -> Vec<String> {
    // By name, then by folder read from its end: the folder that shares the longest end with an item's is then next to
    // it, so no item is compared with every other.
    let order = |&a: &usize, &b: &usize| {
        let (a, b): (&Named<'_>, &Named<'_>) = (&items[a], &items[b]);
        a.name
            .cmp(b.name)
            .then_with(|| components_from_end(&a.folder).cmp(components_from_end(&b.folder)))
    };
    let mut sorted: Vec<usize> = (0..items.len()).collect();
    sorted.sort_by(order);
    // Items of one name in one folder are one place.
    let places: Vec<&[usize]> = sorted.chunk_by(|a, b| order(a, b).is_eq()).collect();
    // How many components each item's folder shares with another place's of its name; `None` when there is none.
    let mut shared: Vec<Option<usize>> = vec![None; items.len()];
    for pair in places.windows(2) {
        let (a, b) = (&items[pair[0][0]], &items[pair[1][0]]);
        if a.name == b.name {
            let same = components_from_end(&a.folder)
                .zip(components_from_end(&b.folder))
                .take_while(|(a, b)| a == b)
                .count();
            for &i in pair.iter().copied().flatten() {
                shared[i] = shared[i].max(Some(same));
            }
        }
    }
    let labels: Vec<String> = items
        .iter()
        .zip(&shared)
        .map(|(item, shared)| match shared {
            None => item.name.to_owned(),
            Some(n) => folder_end(&item.folder, n + 1).unwrap_or_else(|| item.folder.to_string()),
        })
        .collect();
    let cut: Vec<String> = labels
        .iter()
        .zip(&shared)
        .map(|(label, shared)| match shared {
            None => label.clone(),
            Some(_) => shortened(label),
        })
        .collect();
    if count_distinct(&cut) < count_distinct(&labels) {
        labels
    } else {
        cut
    }
}

/// The last `n` components of `folder`, or `None` when it has fewer.
fn folder_end(folder: &str, n: usize) -> Option<String> {
    let mut end: Vec<&str> = components_from_end(folder).take(n).collect();
    end.reverse();
    (end.len() == n).then(|| end.join("/"))
}

/// `label` in at most [`MAX_CHARS`] characters, the last one `…` when it was longer.
fn shortened(label: &str) -> String {
    if label.chars().count() <= MAX_CHARS {
        return label.to_owned();
    }
    let mut cut: String = label.chars().take(MAX_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// How many different labels there are.
fn count_distinct(labels: &[String]) -> usize {
    labels.iter().collect::<HashSet<_>>().len()
}

/// The labels of the items under their keys; a key met again is the same item.
fn by_key<'a>(items: impl Iterator<Item = (&'a str, Named<'a>)>) -> HashMap<&'a str, String> {
    let mut seen = HashSet::new();
    let (keys, items): (Vec<_>, Vec<_>) = items.filter(|(key, _)| seen.insert(*key)).unzip();
    keys.into_iter().zip(distinct(&items)).collect()
}

/// A label per repository.
pub(crate) struct RepoLabels<'a>(HashMap<&'a str, String>);

impl<'a> RepoLabels<'a> {
    /// Labels for the repositories of `contexts`, compared with each other.
    pub(crate) fn of(contexts: impl Iterator<Item = &'a ContextView>) -> Self {
        Self(by_key(contexts.map(|c| (&*c.repo, Named::repo(c)))))
    }

    /// The label of `c`'s repository; its own name when it was not among those compared.
    pub(crate) fn get<'s>(&'s self, c: &'s ContextView) -> &'s str {
        self.0.get(&*c.repo).map_or(&c.repo_name, String::as_str)
    }
}

/// A label per worktree.
pub(crate) struct WorktreeLabels<'a>(HashMap<&'a str, String>);

impl<'a> WorktreeLabels<'a> {
    /// Labels for the worktrees of `contexts`, compared with each other.
    pub(crate) fn of(contexts: impl Iterator<Item = &'a ContextView>) -> Self {
        Self(by_key(
            contexts.map(|c| (worktree_key(c), Named::worktree(c))),
        ))
    }

    /// The label of the worktree `key` (see [`worktree_key`]); its path when it was not among those compared.
    pub(crate) fn get<'s>(&'s self, key: &'s str) -> &'s str {
        self.0.get(key).map_or(key, String::as_str)
    }
}

/// The worktree a context is in: its root, or the repository when it is in none.
pub(crate) fn worktree_key(c: &ContextView) -> &str {
    c.worktree.as_deref().unwrap_or(&c.repo)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A context in the repository `id`, named `name`.
    fn context(name: &str, id: &str) -> ContextView {
        let mut c = ContextView::default();
        c.repo = witty_protocol::WirePath::new(id).expect("fits");
        c.repo_name = witty_protocol::WireChars::cut(name);
        c
    }

    /// The labels of the repositories `(name, id)`.
    fn repos(repos: &[(&str, &str)]) -> Vec<String> {
        let contexts: Vec<ContextView> = repos.iter().map(|(n, id)| context(n, id)).collect();
        let labels = RepoLabels::of(contexts.iter());
        contexts.iter().map(|c| labels.get(c).to_owned()).collect()
    }

    /// The labels of items all named `witty`, in `folders`.
    fn wittys(folders: &[String]) -> Vec<String> {
        let items: Vec<Named<'_>> = folders
            .iter()
            .map(|f| Named {
                name: "witty",
                folder: Cow::Borrowed(f),
            })
            .collect();
        distinct(&items)
    }

    #[test]
    fn repositories_with_one_name_are_told_apart_by_their_folders() {
        /// The `(name, id)`s, and their labels.
        type Case<'a> = (&'a [(&'a str, &'a str)], &'a [&'a str]);
        let cases: [Case<'_>; 8] = [
            (
                &[
                    ("witty", "/home/u/work/witty/.git"),
                    ("witty", "/home/u/forks/witty/.git"),
                ],
                &["work/witty", "forks/witty"],
            ),
            (
                &[
                    ("witty", "/w/a/witty/.git"),
                    ("witty", "/w/b/witty/.git"),
                    ("witty", "/v/a/witty/.git"),
                ],
                &["w/a/witty", "b/witty", "v/a/witty"],
            ),
            (
                &[("witty", "/witty/.git"), ("witty", "/work/witty/.git")],
                &["/witty", "work/witty"],
            ),
            (
                &[("proj", "/x/proj.git"), ("proj", "/x/proj/.git")],
                &["proj.git", "proj"],
            ),
            (
                &[
                    ("sub", "/a/witty/.git/modules/sub"),
                    ("sub", "/b/witty/.git/modules/sub"),
                ],
                &["a/witty/sub", "b/witty/sub"],
            ),
            (
                &[
                    ("witty", "/c/acme/platform/witty/.git"),
                    ("witty", "/c/beta/platform/witty/.git"),
                ],
                &["acme/platform/witty", "beta/platform/witty"],
            ),
            (
                &[
                    ("witty", "/a/witty/.git"),
                    ("witty-old", "/a/witty-old/.git"),
                    ("rio", "/b/rio/.git"),
                ],
                &["witty", "witty-old", "rio"],
            ),
            // The root of the disk is a folder too, and a `/` at the end is no component.
            (
                &[("/", "/.git"), ("a", "/x/a/.git/"), ("a", "/y/a/")],
                &["/", "x/a", "y/a"],
            ),
        ];
        for (ids, labels) in cases {
            assert_eq!(repos(ids), labels, "{ids:?}");
        }
    }

    #[test]
    fn a_submodule_and_a_checkout_in_its_folder_are_one_place() {
        let ids = [
            ("sub", "/a/witty/.git/modules/sub"),
            ("sub", "/a/witty/sub/.git"),
        ];
        assert_eq!(repos(&ids), ["sub", "sub"]);
    }

    #[test]
    fn a_repository_that_was_not_compared_has_its_own_name() {
        let (known, other) = (
            context("witty", "/a/witty/.git"),
            context("rio", "/b/rio/.git"),
        );
        assert_eq!(RepoLabels::of([&known].into_iter()).get(&other), "rio");
    }

    #[test]
    fn folders_are_compared_by_whole_components() {
        let folders = ["/a/witty", "/b/xwitty"].map(str::to_owned);
        assert_eq!(wittys(&folders), ["witty", "xwitty"]);
    }

    #[test]
    fn a_long_label_is_cut_only_while_it_stays_distinct() {
        let long = "p".repeat(199);
        // The parents differ at their first character: the cut labels still do.
        let labels = wittys(&[format!("/x/a{long}/witty"), format!("/x/b{long}/witty")]);
        let kept = "p".repeat(30);
        assert_eq!(labels, [format!("a{kept}…"), format!("b{kept}…")]);
        assert!(labels.iter().all(|l| l.chars().count() == MAX_CHARS));
        // At their last: cut, both would read the same.
        assert_eq!(
            wittys(&[format!("/x/{long}a/witty"), format!("/x/{long}b/witty")]),
            [format!("{long}a/witty"), format!("{long}b/witty")]
        );
        // The cut is between characters, not bytes.
        let wide = "é".repeat(199);
        let kept = "é".repeat(30);
        assert_eq!(
            wittys(&[format!("/x/a{wide}/witty"), format!("/x/b{wide}/witty")]),
            [format!("a{kept}…"), format!("b{kept}…")]
        );
        // 32 characters fit.
        let fits = "p".repeat(25);
        assert_eq!(
            wittys(&[format!("/x/a{fits}/witty"), format!("/x/b{fits}/witty")]),
            [format!("a{fits}/witty"), format!("b{fits}/witty")]
        );
    }

    #[test]
    fn items_in_one_folder_are_not_compared_with_each_other() {
        let pair = ["/src/witty", "/src/witty"].map(str::to_owned);
        assert_eq!(wittys(&pair), ["witty", "witty"]);
        // Another clone is told from both of them.
        let three = ["/src/witty", "/forks/witty", "/src/witty"].map(str::to_owned);
        assert_eq!(wittys(&three), ["src/witty", "forks/witty", "src/witty"]);
        // They were equal before the cut, so they do not stop it.
        let long = "p".repeat(199);
        let (a, b) = (format!("/x/a{long}/witty"), format!("/x/b{long}/witty"));
        let kept = "p".repeat(30);
        assert_eq!(
            wittys(&[a.clone(), a, b]),
            [
                format!("a{kept}…"),
                format!("a{kept}…"),
                format!("b{kept}…")
            ]
        );
    }

    #[test]
    fn a_name_of_its_own_is_never_cut() {
        let name = "n".repeat(60);
        assert_eq!(
            repos(&[(&name, "/a/n/.git"), ("b", "/b/.git")]),
            [&name, "b"]
        );
    }

    /// Every label is the shortest end that no other folder has, checked against each other folder in turn, for all
    /// the folders of up to four components over two names.
    #[test]
    fn each_label_is_the_shortest_end_no_other_folder_has() {
        let mut folders = vec![String::new()];
        let mut from = 0;
        for _ in 0..4 {
            let to = folders.len();
            for i in from..to {
                for name in ["a", "b"] {
                    folders.push(format!("{}/{name}", folders[i]));
                }
            }
            from = to;
        }
        folders.remove(0);
        // Sets with gaps as well as the full one, in which most folders are the end of another.
        for step in 1..=7 {
            let set: Vec<String> = folders.iter().step_by(step).cloned().collect();
            let ends_in = |folder: &str, end: &str| folder.ends_with(&format!("/{end}"));
            let want: Vec<String> = set
                .iter()
                .map(|f| {
                    let parts: Vec<&str> = f[1..].split('/').collect();
                    (1..=parts.len())
                        .map(|k| parts[parts.len() - k..].join("/"))
                        .find(|end| !set.iter().any(|o| o != f && ends_in(o, end)))
                        .unwrap_or_else(|| f.clone())
                })
                .collect();
            assert_eq!(wittys(&set), want, "step {step}");
        }
    }
}
