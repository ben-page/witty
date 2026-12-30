import { BASE, REPO_URL } from '../../site.config.mjs';

const docs = BASE + 'docs/';
const source = REPO_URL + '/blob/main/';

export const features = [
  {
    slug: 'overview', name: 'Overview',
    shot: 'overview',
    alt: 'Witty Overview groups four terminals by status. Add rate limits needs a reply, the API guide is done and two jobs are running.',
    points: [
      ['grid', 'All your projects in one window', 'Give each project a workspace. Single window mode lets you switch projects with all their tabs and panes intact.', 'workspaces'],
      ['activity', 'Know which agent needs you', 'Track Claude Code, Codex and Antigravity. See who’s waiting, what ran and which commands failed.', 'agents'],
      ['branch', 'Review changes beside your terminal', 'Use the built-in Git client and File Browser to inspect changes, trace a line and commit the parts you want.', 'git'],
      ['keyboard', 'Choose your controls and layout', 'Use shortcuts, the command palette or the mouse. Put tabs and menus at the top or bottom.', 'controls'],
      ['terminal', 'Keep sessions running', 'Close the window while tests run. Reopen it to the same terminals, complete with their output.', 'terminal'],
    ],
  },
  {
    slug: 'workspaces', name: 'Workspaces',
    shot: 'done',
    alt: 'A finished API guide, a pending migration, a development server and a token refresh fix share a tab bar with separate Git branches.',
    points: [
      ['grid', 'Single window mode', 'Gather every workspace in one window. Launch Witty again to bring it forward. The New Window shortcut creates a workspace there.', docs + 'workspaces/#window-modes'],
      ['folder', 'A workspace per repository', 'Let Witty group new tabs by repository. Search saved folders and running projects with Ctrl+Shift+E.', docs + 'workspaces/#auto-workspace-per-repo'],
      ['split', 'Build a layout you can reuse', 'Split, stack or float panes. Zoom in on a failing test, then return to the layout you saved.', docs + 'workspaces/#save-and-open-a-layout'],
      ['terminal', 'Keep a scratch terminal nearby', 'Press F12 for a shell in this workspace. Promote it to a tab when a quick check turns into a longer job.', docs + 'workspaces/#windows-and-the-scratch-terminal'],
      ['windows', 'Prefer separate windows?', 'Choose one window per workspace, or group several in each window with Freeform.', docs + 'workspaces/#window-modes'],
    ],
  },
  {
    slug: 'agents', name: 'Agents',
    shot: 'needs-you',
    alt: 'An amber dot marks the Add rate limits tab while Claude Code waits for permission to run a migration.',
    points: [
      ['notify', 'Spot requests for input', 'An amber dot means Needs you, a blue ring means Working and a green dot means Done. Open Overview with Ctrl+Shift+O.', docs + 'notifications-and-tray/#the-overview'],
      ['activity', 'Inspect the commands behind a reply', 'Press Ctrl+Shift+Y to see shell commands, durations and results. Expand a command to read its output.', docs + 'agents/#the-activity-panel'],
      ['extensions', 'Extensions for each agent', 'Claude Code uses local transcripts. Codex combines session history with hooks. Antigravity reports status directly and uses hooks for commands.', docs + 'agents/'],
      ['messages', 'Agent-to-agent messaging · In development', 'A Claude Code session will be able to ask Codex for a review across terminals. You decide which tools can exchange messages and when to stop them.', REPO_URL + '/issues/136'],
    ],
    links: [
      ['Claude Code', docs + 'agents/#claude-code'],
      ['Codex', docs + 'agents/#codex'],
      ['Antigravity', docs + 'agents/#antigravity'],
    ],
  },
  {
    slug: 'git', name: 'Git & files',
    shot: 'working',
    alt: 'The fix/token-refresh worktree is active. The terminal shows a failing test, the code change and the passing rerun.',
    points: [
      ['branch', 'Give each agent a branch', 'Create a worktree and launch an agent there. Tab labels show the branch and a shared colour identifies the repository.', docs + 'agents-in-worktrees/'],
      ['git', 'Open the Git client', 'Press Ctrl+Shift+G to compare commits, trace a line through history or review a diff beside your terminals.', docs + 'workspaces/#git-tabs'],
      ['check', 'Stage just the lines you want', 'Select lines in a diff, then stage, commit and push. Resolve conflicts in the Git tab. Go to Terminal takes you back to the agent.', docs + 'workspaces/#stage-and-commit'],
      ['folder', 'Browse committed files', 'Ctrl+Shift+B opens the File Browser at HEAD. Select an earlier commit in History and open File Tree to see that revision.', docs + 'workspaces/#find-your-way-around'],
    ],
  },
  {
    slug: 'controls', name: 'Controls',
    shot: 'light',
    alt: 'Witty in a light colour scheme with the menu above two rows of tabs, each showing its branch.',
    points: [
      ['keyboard', 'Stay on the keyboard', 'Remap shortcuts, use menu chords and move between panes with Alt and the arrow keys. Toggle Witty shortcuts with Ctrl+Shift+L.', docs + 'keyboard/#remapping'],
      ['search', 'Find any menu command', 'Press Ctrl+Shift+P and type a few letters in the command palette. Press Enter or click the result.', docs + 'keyboard/'],
      ['pointer', 'Use the mouse throughout', 'Click through menus, right-click a tab to move it to another workspace or drag a divider to resize a split.', docs + 'keyboard/#mouse'],
      ['tabs', 'Wrap tabs or scroll a single row', 'Choose Wrap or Scroll. Put the tab bar at the top or bottom and choose how branches and repositories are marked.', docs + 'settings/#tabs'],
      ['settings', 'Move the menu independently', 'Set the menu bar to the top or bottom. Change colours, fonts and profiles in Settings or edit config.toml.', docs + 'settings/#menus'],
    ],
  },
  {
    slug: 'terminal', name: 'Terminal',
    points: [
      ['terminal', 'Close the window, keep the work', 'A background server keeps jobs alive. After logout or a reboot, your layout returns with fresh shells and you choose which sessions to resume.', docs + 'keep-terminals-running/'],
      ['image', 'See plots and screenshots inline', 'Display Kitty graphics, sixel and iTerm2 images. Ctrl+click a local file path to read it alongside your session.', docs + 'inline-images/'],
      ['search', 'Find the output you need', 'Search scrollback, jump between prompts and select text from the keyboard. Use a screen reader to follow terminal output.', docs + 'accessibility/'],
      ['check', 'Terminal Ninja coverage', 'Witty covers all 37 features in the Linux matrix. The recorded run passed 33 by default. Three need optional settings. In-band resize arrived later.', source + 'docs/engineering/terminal-ninja.md'],
    ],
    links: [
      ['Test report', source + 'docs/engineering/terminal-ninja.md'],
      ['Resize tests', source + 'crates/witty-vt/tests/sequences/size_reports.rs'],
    ],
  },
] as const;

export type Feature = typeof features[number];

export function featureUrl(slug: string) {
  return slug === 'overview' ? BASE : BASE + 'features/' + slug + '/';
}
