import { BASE, REPO_URL } from '../../site.config.mjs';

const docs = BASE + 'docs/';
const recoveryGuide = docs + 'workspaces/#after-a-crash-a-reboot-or-an-upgrade';
const source = REPO_URL + '/blob/main/';

export const features = [
  {
    slug: 'overview', name: 'Overview',
    points: [
      ['grid', 'One window, a workspace per project', 'In Single window mode, switching to Docs hides Harbor’s tabs and panes. Its agents keep running.', docs + 'workspaces/#window-modes', 'overview'],
      ['activity', 'Know which agent needs you', 'Spot requests from Claude Code, Codex and Antigravity across projects. Reply right from Overview.', docs + 'agents/', 'needs-you'],
      ['branch', 'Review changes beside your terminal', 'Use the built-in Git client to stage lines, merge and rebase. Open any revision in the File Browser.', docs + 'workspaces/#git-tabs', 'git'],
      ['keyboard', 'Choose your controls and layout', 'Use shortcuts, the command palette or the mouse. Put tabs and menus at the top or bottom.', docs + 'settings/#tabs', 'light'],
      ['terminal', 'Resume after a crash or reboot', 'Jobs keep running when you close a window. After a reboot, your tabs return and you choose which agents to resume.', recoveryGuide, 'recovery'],
    ],
  },
  {
    slug: 'workspaces', name: 'Workspaces',
    points: [
      ['grid', 'Switch projects in Single window mode', 'Pick Harbor, Storefront or Docs to see just that project’s tabs. Switch back to find the same agents, shells and panes.', docs + 'workspaces/#window-modes', 'workspaces'],
      ['folder', 'Route new tabs by repository', 'Turn on automatic workspaces to send each tab to the right project. Ctrl+Shift+E finds running projects and saved folders.', docs + 'workspaces/#auto-workspace-per-repo', 'manager'],
      ['split', 'Build a layout you can reuse', 'Split, stack or float panes. Zoom in on a failing test, then return to the layout you saved.', docs + 'workspaces/#save-and-open-a-layout', 'split'],
      ['terminal', 'Keep a scratch terminal nearby', 'Press F12 for a shell in this workspace. Promote it to a tab when a quick check turns into a longer job.', docs + 'workspaces/#windows-and-the-scratch-terminal', 'scratch'],
      ['windows', 'Choose how windows work', 'Launch Witty again to bring your single window forward. Or choose Freeform to group projects, or one window per workspace.', docs + 'workspaces/#window-modes', 'windows'],
    ],
  },
  {
    slug: 'agents', name: 'Agents',
    points: [
      ['notify', 'Read agent status on each tab', 'An amber dot means Needs you, a blue ring means Working and a green dot means Done. Open Overview with Ctrl+Shift+O.', docs + 'notifications-and-tray/#the-overview', 'done'],
      ['activity', 'Inspect the commands behind a reply', 'Press Ctrl+Shift+Y to see shell commands, durations and results. Expand a command to read its output.', docs + 'agents/#the-activity-panel', 'working'],
      ['extensions', 'Extensions for each agent', 'Claude Code uses local transcripts. Codex combines session history with hooks. Antigravity reports status directly and uses hooks for commands.', docs + 'agents/', 'extensions'],
      ['messages', 'Agent-to-agent messaging', 'Let Claude Code ask Codex to review a change in another terminal. You choose which tools can talk to each other and when to stop the exchange.', docs + 'agents/', 'messaging'],
    ],
    links: [
      ['Claude Code', docs + 'agents/#claude-code'],
      ['Codex', docs + 'agents/#codex'],
      ['Antigravity', docs + 'agents/#antigravity'],
    ],
  },
  {
    slug: 'git', name: 'Git & files',
    points: [
      ['git', 'Explore the Git client', 'Ctrl+Shift+G opens Git. Compare branches in History, trace a line with blame or give each agent a worktree.', docs + 'workspaces/#git-tabs', 'history'],
      ['check', 'Stage just the changes you want', 'Review split or unified diffs. Stage files, hunks or individual lines, then commit, amend or stash.', docs + 'workspaces/#stage-and-commit', 'stage'],
      ['branch', 'Merge and resolve conflicts', 'See the base, your branch and incoming changes together. Accept either side, combine both or edit the result.', docs + 'workspaces/#integrate-and-resolve-conflicts', 'merge'],
      ['activity', 'Rewrite history with interactive rebase', 'Reorder, split, squash or drop commits. Cherry-pick a fix or recover a previous tip from the reflog.', docs + 'workspaces/#rewrite-and-recover-history', 'rebase'],
      ['folder', 'Browse files at any commit', 'Ctrl+Shift+B opens the File Browser at HEAD. Select a commit in History to read older files without switching branches.', docs + 'workspaces/#find-your-way-around', 'files'],
    ],
  },
  {
    slug: 'controls', name: 'Controls',
    points: [
      ['keyboard', 'Stay on the keyboard', 'Remap shortcuts, use menu chords and move between panes with Alt and the arrow keys. Toggle Witty shortcuts with Ctrl+Shift+L.', docs + 'keyboard/#remapping', 'shortcuts'],
      ['search', 'Find any menu command', 'Press Ctrl+Shift+P and type a few letters in the command palette. Press Enter or click the result.', docs + 'keyboard/', 'palette'],
      ['pointer', 'Use the mouse throughout', 'Click through menus, right-click a tab to move it to another workspace or drag a divider to resize a split.', docs + 'keyboard/#mouse', 'tabs'],
      ['tabs', 'Wrap tabs or scroll one row', 'Wrap shows all tabs across rows. Scroll keeps one row. Use the arrows or scroll sideways to reach more tabs.', docs + 'settings/#tabs', 'wrap'],
      ['settings', 'Put tabs and menus where you want', 'Move either bar to the top or bottom in Settings. Keep both together or put them on opposite edges.', docs + 'settings/#menus', 'bottom'],
    ],
  },
  {
    slug: 'terminal', name: 'Terminal',
    points: [
      ['windows', 'Resume after a crash or reboot', 'After a reboot, fresh shells open in your saved folders. Choose which Claude Code or Codex sessions to resume.', recoveryGuide, 'recovery'],
      ['terminal', 'Keep jobs running', 'Close the window while tests run. On Linux, witty-keeper can even keep jobs alive if the Witty server crashes.', docs + 'keep-terminals-running/', 'sessions'],
      ['image', 'See plots and screenshots inline', 'Display Kitty graphics, sixel and iTerm2 images. Ctrl+click a local file path to read it alongside your session.', docs + 'inline-images/', 'images'],
      ['search', 'Find the output you need', 'Search scrollback, jump between prompts and select text from the keyboard. Use a screen reader to follow terminal output.', docs + 'accessibility/', 'search'],
      ['check', 'Terminal Ninja coverage', 'Witty covers all 37 features in the Linux matrix. The recorded run passed 33 by default. Three need optional settings. In-band resize arrived later.', source + 'docs/engineering/terminal-ninja.md', 'protocols'],
    ],
    links: [
      ['Protocol inventory', source + 'docs/engineering/vt-inventory.md'],
      ['Resize tests', source + 'crates/witty-vt/tests/sequences/size_reports.rs'],
    ],
  },
] as const;

export type Feature = typeof features[number];

export function featureUrl(slug: string) {
  return slug === 'overview' ? BASE : BASE + 'features/' + slug + '/';
}
