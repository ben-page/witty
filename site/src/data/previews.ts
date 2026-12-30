import shots from './shots.json';

const descriptions = {
  overview: 'Overview groups four terminals by status. One needs a reply, one is done and two are working.',
  'needs-you': 'An amber dot marks Add rate limits while Claude Code waits for permission to run a migration.',
  done: 'Tabs for an API guide, a migration, a development server and a token refresh fix show separate Git branches.',
  working: 'The agent runs a failing test, changes the code and reruns the test successfully.',
  light: 'A light colour scheme with the menu above two rows of tabs, each showing its branch.',
  workspaces: 'The Workspace menu offers commands to switch workspaces, move tabs and save layouts.',
  manager: 'Workspace Manager shows a searchable list of projects and a button to add a workspace.',
  split: 'A test run on the left and a development server on the right share one tab.',
  scratch: 'A temporary shell opens over the current session.',
  git: 'The Git client shows an unstaged change to session.rs beside a unified diff.',
  stage: 'A single new line is selected in the Git diff. Stage 1 line is ready.',
  files: 'The File Browser shows the committed README and the project tree on the token refresh branch.',
  shortcuts: 'Witty lists its keyboard shortcuts by command.',
  palette: 'Searching for pane in the command palette shows matching commands and shortcuts.',
  tabs: 'The Tab menu shows commands for managing, moving and reopening tabs.',
  bottom: 'A single scrolling row of tabs sits below the terminal.',
  menus: 'The File menu opens upwards from the bottom of the window.',
  search: 'A search for refresh highlights matches in the agent’s output.',
  images: 'An API latency plot appears inline between a benchmark command and the path to its output.',
};

const diagrams = {
  sessions: 'The same test run continues on the Witty server while the window is closed. When you reopen it, the results are waiting.',
  windows: 'Single window groups all workspaces. Freeform lets you group some. Window per workspace keeps each separate.',
  extensions: 'Witty reads Claude Code transcripts, Codex history and hooks, and Antigravity status reports and hooks.',
  messaging: 'Planned workflow with your permission. Claude Code asks Codex for a review, Codex replies and you decide what to commit.',
  protocols: 'Witty supports Kitty keyboard, SGR mouse, truecolor, CJK, Nerd Fonts, sixel, Kitty and iTerm2 images, OSC 52 clipboard, OSC 8 links and in-band resize.',
};

export function preview(name: keyof typeof descriptions | keyof typeof diagrams) {
  if (name in diagrams) {
    return {
      wide: { file: 'diagrams/' + name + '.svg', width: 800, height: 600 },
      narrow: null, alt: diagrams[name as keyof typeof diagrams],
      caption: name === 'messaging' ? 'Proposed workflow' : 'How it works',
    };
  }
  const shot = shots.find(s => s.name === name);
  if (!shot) throw new Error('Missing capture for ' + name);
  return { ...shot, alt: descriptions[name as keyof typeof descriptions], caption: 'Witty · Scripted example' };
}
