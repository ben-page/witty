//! What a tab shows of its first pane's git context: a branch label,
//! a per-repo tint, and the repo's name and path for its tooltip. The
//! `labels` module distinguishes clones for the tab's accessibility label
//! and the Overview.
//!
//! Pure: the server sends each terminal's context in `WorkspaceView`; the
//! client never reads git or the filesystem. Decorations are computed when a
//! workspace view arrives or the settings change, never per frame.

mod labels;

pub(crate) use labels::{RepoLabels, WorktreeLabels, repo_folder, worktree_key};
use witty_config::Rgb;
use witty_protocol::{BranchView, WorkspaceView};

/// The palette slots a repo tint is drawn from: the 12 chromatic ANSI
/// colours, normal then bright (no black, white or grey).
pub const TINT_SLOTS: [usize; 12] = [1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14];

/// Branch names longer than this many characters are cut with an ellipsis.
pub const MAX_BRANCH_LABEL: usize = 24;

/// Hex digits of a detached commit shown in a label.
const DETACHED_HEX: usize = 7;

/// The 32-bit FNV-1a hash of `s`'s UTF-8 bytes.
#[must_use]
pub fn fnv1a32(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// The palette slot tinting repository `repo`: stable across runs, worktrees
/// and windows.
#[must_use]
pub fn tint_slot(repo: &str) -> usize {
    TINT_SLOTS[fnv1a32(repo) as usize % TINT_SLOTS.len()]
}

/// A branch label from a terminal or an interactive Git read.
pub(crate) fn short_branch(name: &str) -> String {
    match name.char_indices().nth(MAX_BRANCH_LABEL) {
        Some((cut, _)) => format!("{}…", &name[..cut]),
        None => name.to_owned(),
    }
}

/// The label for a branch: the name cut to [`MAX_BRANCH_LABEL`] characters,
/// `@` and 7 hex digits when detached, nothing when unknown.
#[must_use]
pub fn branch_label(b: &BranchView) -> Option<String> {
    match b {
        BranchView::Named(name) => Some(short_branch(name)),
        BranchView::Detached(id) => Some(format!(
            "@{}",
            id.chars().take(DETACHED_HEX).collect::<String>()
        )),
        BranchView::Unknown => None,
    }
}

/// What one tab draws beyond its title.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabDeco {
    /// The visible branch label. The tooltip reads the full branch from the terminal.
    pub branch: Option<String>,
    /// The repo tint, if the first pane is in a repository.
    pub tint: Option<Rgb>,
    /// The repo's name, if the first pane is in a repository.
    pub repo_name: Option<String>,
    /// The path suffix to announce in place of the name when tabs show different clones of that name.
    pub repo_label: Option<String>,
    /// The repo's path, if the first pane is in a repository: its
    /// worktree's root, or the repo's git directory when it has none.
    pub repo_path: Option<String>,
}

/// Refills `out` with one [`TabDeco`] per tab of `ws`, from each tab's
/// first pane, which its title is from too: none for a pane on another host,
/// whose context is not where it works. Reuses `out`'s capacity.
pub fn tab_decos(
    ws: &WorkspaceView,
    palette: &[Rgb; 16],
    show_agent_branches: bool,
    out: &mut Vec<TabDeco>,
) {
    out.clear();
    let contexts: Vec<_> = ws
        .tabs
        .iter()
        .map(|tab| match &tab.content {
            witty_protocol::TabContentView::Git { folder, .. } => {
                let path = folder.as_ref()?;
                ws.terminals
                    .iter()
                    .filter_map(|t| t.context.as_ref())
                    .find(|c| c.worktree.as_ref().unwrap_or(&c.repo) == path)
                    .map(|c| (c, true))
            }
            witty_protocol::TabContentView::Terminals { .. } => {
                let first = tab.first()?;
                let term = ws.terminals.iter().find(|t| t.id == first)?;
                let show_branch = term.agent.is_none() || show_agent_branches;
                Some((term.local_context()?, show_branch))
            }
        })
        .collect();
    let labels = RepoLabels::of(contexts.iter().flatten().map(|(c, _)| *c));
    out.extend(
        contexts
            .into_iter()
            .zip(ws.tabs.iter())
            .map(|(ctx, tab)| match ctx {
                Some((c, show_branch)) => {
                    let label = labels.get(c);
                    TabDeco {
                        branch: if show_branch {
                            branch_label(&c.branch)
                        } else {
                            None
                        },
                        tint: Some(palette[tint_slot(&c.repo)]),
                        repo_name: Some(c.repo_name.to_string()),
                        repo_label: (label != c.repo_name.as_str()).then(|| label.to_owned()),
                        repo_path: Some(c.worktree.as_ref().unwrap_or(&c.repo).to_string()),
                    }
                }
                None => match &tab.content {
                    witty_protocol::TabContentView::Git {
                        folder: Some(path), ..
                    } => TabDeco {
                        repo_path: Some(path.to_string()),
                        tint: Some(palette[tint_slot(path)]),
                        ..TabDeco::default()
                    },
                    _ => TabDeco::default(),
                },
            }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::{ContextView, TabView, TerminalId, TerminalView};

    fn palette() -> [Rgb; 16] {
        std::array::from_fn(|i| Rgb(u8::try_from(i).unwrap_or(0), 0, 0))
    }

    fn ctx(repo: &str, worktree: Option<&str>, branch: BranchView) -> ContextView {
        let mut c = ContextView::default();
        c.repo = witty_protocol::WirePath::new(repo.to_owned()).expect("fits");
        c.repo_name =
            witty_protocol::WireChars::cut(format!("name-of-{}", worktree.unwrap_or("main")));
        c.worktree = worktree.and_then(witty_protocol::WirePath::new);
        c.branch = branch;
        c
    }

    fn term(id: u64, context: Option<ContextView>) -> TerminalView {
        let mut t = TerminalView::default();
        t.id = TerminalId::from(id);
        t.context = context;
        t
    }

    fn tab(focused: u64) -> TabView {
        let mut t = TabView::default();
        t.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView::default(),
            focused: TerminalId::from(focused),
        };
        let pane = witty_protocol::LayoutNode::Leaf(TerminalId::from(focused));
        t.layout_mut().expect("terminal tab").nodes = [pane].into();
        t
    }

    #[test]
    fn fnv1a_matches_reference_vectors() {
        assert_eq!(fnv1a32(""), 0x811c_9dc5);
        assert_eq!(fnv1a32("a"), 0xe40c_292c);
        assert_eq!(fnv1a32("foobar"), 0xbf9c_f968);
    }

    #[test]
    fn tint_slot_is_stable_and_in_slots() {
        assert_eq!(tint_slot("a"), 5);
        for i in 0..100 {
            assert!(TINT_SLOTS.contains(&tint_slot(&format!("/repo/{i}/.git"))));
        }
    }

    #[test]
    fn branch_labels() {
        assert_eq!(
            branch_label(&BranchView::Named(witty_protocol::WireName::cut("main"))).as_deref(),
            Some("main")
        );
        let long = "x".repeat(30);
        let want = format!("{}…", "x".repeat(24));
        assert_eq!(
            branch_label(&BranchView::Named(witty_protocol::WireChars::cut(long))),
            Some(want)
        );
        assert_eq!(
            branch_label(&BranchView::Detached(witty_protocol::WireName::cut(
                "1a2b3c4d5"
            )))
            .as_deref(),
            Some("@1a2b3c4")
        );
        assert_eq!(branch_label(&BranchView::Unknown), None);
    }

    #[test]
    fn decos_follow_the_tabs_terminal() {
        let repo = "/r/.git";
        let mut ws = WorkspaceView::default();
        ws.terminals = [
            term(1, None),
            term(
                2,
                Some(ctx(
                    repo,
                    None,
                    BranchView::Named(witty_protocol::WireName::cut("dev")),
                )),
            ),
        ]
        .into();
        ws.tabs = [tab(1)].into();
        let mut out = Vec::new();
        tab_decos(&ws, &palette(), false, &mut out);
        assert_eq!(out, vec![TabDeco::default()]);
        ws.tabs = [tab(2)].into();
        tab_decos(&ws, &palette(), false, &mut out);
        assert_eq!(
            out,
            vec![TabDeco {
                branch: Some("dev".into()),
                tint: Some(palette()[tint_slot(repo)]),
                repo_name: Some("name-of-main".into()),
                repo_label: None,
                repo_path: Some(repo.into()),
            }]
        );
    }

    #[test]
    fn a_split_tab_keeps_its_first_panes_deco() {
        use witty_protocol::{LayoutNode, SplitDir, WireName};
        let on = |repo, branch| {
            let branch = BranchView::Named(WireName::cut(branch));
            Some(ctx(repo, None, branch))
        };
        let mut ws = WorkspaceView::default();
        ws.terminals = [
            term(1, on("/a/.git", "main")),
            term(2, on("/b/.git", "dev")),
        ]
        .into();
        ws.tabs = [tab(1)].into();
        let mut alone = Vec::new();
        tab_decos(&ws, &palette(), false, &mut alone);
        assert_eq!(alone[0].branch.as_deref(), Some("main"));
        for focused in [1, 2] {
            let mut split = tab(focused);
            split.layout_mut().expect("terminal tab").nodes = [
                LayoutNode::Split {
                    dir: SplitDir::Right,
                    ratio: 0.5,
                },
                LayoutNode::Leaf(TerminalId::from(1)),
                LayoutNode::Leaf(TerminalId::from(2)),
            ]
            .into();
            ws.tabs = [split].into();
            let mut out = Vec::new();
            tab_decos(&ws, &palette(), false, &mut out);
            assert_eq!(out, alone, "focus on {focused}");
        }
    }

    #[test]
    fn a_tab_on_another_host_has_no_deco() {
        let main = BranchView::Named(witty_protocol::WireName::cut("main"));
        let mut remote = term(1, Some(ctx("/r/.git", Some("/r"), main.clone())));
        remote.place = Some(witty_protocol::PlaceView {
            label: witty_protocol::WireName::cut("build-box"),
            heading: witty_protocol::WireName::cut("build-box"),
        });
        // A local clone of the same name: the remote tab's folder does not make its label longer.
        let mut clone = ctx("/fork/.git", Some("/fork"), main);
        clone.repo_name = witty_protocol::WireName::cut("name-of-/r");
        let mut git = tab(1);
        git.content = witty_protocol::TabContentView::Git {
            folder: witty_protocol::WirePath::new("/r"),
            source: None,
            page: witty_protocol::GitPageView::History,
        };
        let mut ws = WorkspaceView::default();
        ws.terminals = [remote, term(2, Some(clone))].into();
        ws.tabs = [tab(1), tab(2)].into();
        let mut out = Vec::new();
        tab_decos(&ws, &palette(), true, &mut out);
        assert_eq!(out[0], TabDeco::default());
        assert_eq!(out[1].branch.as_deref(), Some("main"));
        assert_eq!(out[1].repo_label, None);
        // A Git tab shows a folder on this machine: what is known of it stays.
        ws.tabs = [git].into();
        tab_decos(&ws, &palette(), true, &mut out);
        assert_eq!(out[0].branch.as_deref(), Some("main"));
    }

    #[test]
    fn same_repo_tabs_share_a_tint_across_worktrees() {
        let mut ws = WorkspaceView::default();
        ws.terminals = [
            term(
                1,
                Some(ctx(
                    "/r/.git",
                    None,
                    BranchView::Named(witty_protocol::WireName::cut("main")),
                )),
            ),
            term(
                2,
                Some(ctx(
                    "/r/.git",
                    Some("/wt"),
                    BranchView::Named(witty_protocol::WireName::cut("feat")),
                )),
            ),
        ]
        .into();
        ws.tabs = [tab(1), tab(2)].into();
        let mut out = Vec::new();
        tab_decos(&ws, &palette(), false, &mut out);
        assert_eq!(out.len(), 2);
        assert!(out[0].tint.is_some());
        assert_eq!(out[0].tint, out[1].tint);
        // The path is the worktree's, where there is one.
        assert_eq!(out[1].repo_path.as_deref(), Some("/wt"));
    }

    #[test]
    fn no_context_no_deco() {
        let mut ws = WorkspaceView::default();
        ws.terminals = [term(1, None)].into();
        ws.tabs = [tab(1), tab(9)].into();
        let mut out = vec![TabDeco {
            branch: Some("stale".into()),
            repo_name: Some("stale".into()),
            ..TabDeco::default()
        }];
        tab_decos(&ws, &palette(), false, &mut out);
        assert_eq!(out, vec![TabDeco::default(); 2]);
    }
}
