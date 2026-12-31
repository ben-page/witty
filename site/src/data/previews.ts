import shots from './shots.json';

const descriptions = {
  overview: 'Overview separates Docs, Storefront and Harbor. The Harbor migration needs a reply while Docs checks links and Storefront runs a preview server.',
  'needs-you': 'An amber dot marks Add rate limits while Claude Code waits for permission to run a migration.',
  done: 'Tabs for an API guide, a migration, a development server and a token refresh fix show separate Git branches.',
  working: 'The agent runs a failing test, changes the code and reruns the test successfully.',
  light: 'Witty in a light theme with the menu and tabs above the terminal.',
  workspaces: 'Docs is selected in the workspace switcher. Harbor and Storefront are available in the same window.',
  manager: 'Workspace Manager lists Docs, Harbor and Storefront with their running status.',
  split: 'A test run on the left and a development server on the right share one tab.',
  scratch: 'A temporary shell opens over the current session.',
  git: 'The Git client shows an unstaged change to session.rs beside a unified diff.',
  history: 'A commit graph shows the token refresh branch alongside the repository’s branches, worktrees and tags.',
  rebase: 'The commit menu offers interactive rebase, merge, cherry-pick and revert.',
  merge: 'The conflict editor shows the merge base, the current and incoming versions, and the editable result.',
  stage: 'The working copy shows the new line in session.rs and controls for staging a selection.',
  files: 'The File Browser shows the committed README and the project tree on the token refresh branch.',
  shortcuts: 'Witty lists its keyboard shortcuts by command.',
  palette: 'Searching for pane in the command palette shows matching commands and shortcuts.',
  tabs: 'The Tab menu shows commands for managing, moving and reopening tabs.',
  wrap: 'The project’s open tabs wrap onto a second row above the terminal.',
  scroll: 'The same tabs share a single row with scroll arrows at the ends.',
  both: 'Both the tabs and the menu are below the terminal.',
  bottom: 'The menu is above the terminal and the tabs are below it.',
  menus: 'The tabs are above the terminal and the menu is below it.',
  search: 'A search for refresh highlights matches in the agent’s output.',
  images: 'An API latency plot appears inline between a benchmark command and the path to its output.',
};

const diagrams = {
  recovery: 'On Linux, a running witty-keeper keeps jobs alive through a server crash. After a reboot or a crash without the keeper, Witty restores the layout with fresh shells and asks before resuming a known agent session.',
  sessions: 'The same test run continues on the Witty server while the window is closed. When you reopen it, the results are waiting.',
  windows: 'Single window groups all workspaces. Freeform lets you group some. Window per workspace keeps each separate.',
  extensions: 'Witty reads Claude Code transcripts, Codex history and hooks, and Antigravity status reports and hooks.',
  messaging: 'With your permission, Claude Code asks Codex for a review, Codex replies and you decide what to commit.',
  protocols: 'Witty supports Kitty keyboard, SGR mouse, truecolor, CJK, Nerd Fonts, sixel, Kitty and iTerm2 images, OSC 52 clipboard, OSC 8 links and in-band resize.',
};

type Screenshot = keyof typeof descriptions;
type Diagram = keyof typeof diagrams;

const comparisons = {
  light: [['light', 'Both at the top'], ['both', 'Both at the bottom']],
  wrap: [['wrap', 'Wrap · All tabs visible'], ['scroll', 'Scroll · One row']],
  bottom: [['bottom', 'Menu above · Tabs below'], ['menus', 'Tabs above · Menu below']],
} as const;

function capture(name: Screenshot, label = '') {
  const shot = shots.find(s => s.name === name);
  if (!shot) throw new Error('Missing capture for ' + name);
  return { ...shot, alt: descriptions[name], label };
}

export function preview(name: Screenshot | Diagram) {
  if (name in diagrams) {
    return [{
      wide: { file: 'diagrams/' + name + '.svg', width: 800, height: 600 },
      narrow: null, alt: diagrams[name as keyof typeof diagrams],
      label: '',
    }];
  }
  if (name in comparisons) {
    return comparisons[name as keyof typeof comparisons].map(([key, label]) => capture(key, label));
  }
  return [capture(name as Screenshot)];
}
