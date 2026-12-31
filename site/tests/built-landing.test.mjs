import assert from 'node:assert/strict';
import test from 'node:test';
import { globSync, readFileSync, statSync } from 'node:fs';
import { parse } from 'parse5';
import { attr, elements, text } from './html.mjs';
import { BASE, REPO_URL } from '../site.config.mjs';
import release from '../src/data/release.json' with { type: 'json' };
import shots from '../src/data/shots.json' with { type: 'json' };

const page = parse(readFileSync('dist/index.html', 'utf8'));
const topics = ['overview', 'workspaces', 'agents', 'git', 'controls', 'terminal'];
const href = topic => topic === 'overview' ? BASE : BASE + 'features/' + topic + '/';
const topicPage = topic => parse(readFileSync('dist/' + href(topic).slice(BASE.length) + 'index.html', 'utf8'));

test('the_landing_page_offers_only_available_downloads', () => {
  const links = elements(page, 'a');
  assert.ok(links.some(a => attr(a, 'href') === REPO_URL && text(a) === 'View on GitHub'));
  const install = links.find(a => text(a).trim() === 'Install Witty');
  if (release.placeholder) {
    assert.ok(install);
    assert.equal(attr(install, 'href'), '#install');
    assert.ok(!links.some(a => attr(a, 'href')?.includes('/download/') || text(a).includes('Coming soon')));
    return;
  }
  assert.equal(install, undefined);
  const amber = links.filter(a => attr(a, 'class')?.split(' ').includes('amber'));
  assert.equal(amber.length, 1);
  assert.equal(attr(amber[0], 'href'), BASE + 'download/');
  assert.equal(text(amber[0]).trim(), 'Download ' + release.label);
});

test('the_first_screen_addresses_people_and_covers_the_workflow', () => {
  const [main] = elements(page, 'main');
  const copy = text(main).replace(/\s+/g, ' ');
  assert.match(text(elements(main, 'h1')[0]), /humans.*coding agents/i);
  for (const term of ['Linux', 'Windows', 'macOS', 'Single window', 'Claude Code', 'Codex',
      'Antigravity', 'Git client', 'File Browser', 'command palette']) {
    assert.ok(copy.includes(term), term);
  }
});

test('each_feature_is_a_static_page_with_the_same_index', () => {
  for (const topic of topics) {
    const view = topicPage(topic);
    const nav = elements(view, 'nav').find(n => attr(n, 'aria-label') === 'Features');
    assert.ok(nav, topic);
    const items = elements(nav, 'a');
    assert.deepEqual(items.map(a => attr(a, 'href')), topics.map(href));
    assert.deepEqual(items.filter(a => attr(a, 'aria-current') === 'page').map(a => attr(a, 'href')), [href(topic)]);
    assert.equal(elements(view, 'button').length, 0);
  }
});

test('every_point_selects_a_distinct_preview_and_links_to_its_guide', () => {
  for (const topic of topics) {
    const view = topicPage(topic);
    const points = elements(view, 'article');
    assert.ok(points.length >= 4, topic);
    const previews = new Set();
    for (const [i, point] of points.entries()) {
      const [control] = elements(point, 'input');
      assert.equal(attr(control, 'type'), 'radio');
      assert.equal(attr(control, 'name'), 'preview');
      assert.equal(attr(control, 'checked') !== undefined, i === 0);
      assert.equal(attr(elements(point, 'label')[0], 'for'), attr(control, 'id'));
      const [figure] = elements(point, 'figure');
      const [image] = elements(figure, 'img');
      assert.ok(attr(image, 'alt')?.trim());
      const [full] = elements(figure, 'a');
      const guide = elements(elements(figure, 'figcaption')[0], 'a').at(-1);
      assert.equal(attr(full, 'href'), attr(image, 'src'));
      assert.match(attr(guide, 'href'), /\/docs\/|\/issues\//);
      previews.add(attr(image, 'src'));
    }
    assert.equal(previews.size, points.length, topic);
  }
});

test('the_tour_uses_real_responsive_captures_with_descriptions', () => {
  const used = new Set();
  for (const topic of topics) {
    for (const picture of elements(topicPage(topic), 'picture')) {
      const [img] = elements(picture, 'img');
      const shot = shots.find(s => BASE + s.wide.file === attr(img, 'src'));
      assert.ok(shot, topic);
      assert.ok(attr(img, 'alt')?.trim());
      assert.equal(attr(img, 'width'), String(shot.wide.width));
      if (shot.narrow) {
        const [source] = elements(picture, 'source');
        assert.equal(attr(source, 'media'), '(max-width: 640px)');
        assert.equal(attr(source, 'srcset'), BASE + shot.narrow.file);
      }
      used.add(shot.name);
    }
  }
  assert.deepEqual(used, new Set(shots.map(s => s.name)));
});

test('the_footer_says_what_the_spec_requires', () => {
  const [footer] = elements(page, 'footer');
  assert.ok(footer);
  const copy = text(footer).replace(/\s+/g, ' ');
  assert.ok(copy.includes('Witty is free and open source, under the MIT or Apache-2.0 licence.'));
  assert.ok(copy.includes('Claude Code is a product of Anthropic. Witty is not affiliated with Anthropic.'));
  assert.deepEqual(Object.fromEntries(elements(footer, 'a').map(a => [text(a), attr(a, 'href')])), {
    'View on GitHub': REPO_URL, Issues: REPO_URL + '/issues', 'Security policy': REPO_URL + '/blob/main/SECURITY.md', Docs: BASE + 'docs/',
  });
});

test('version_data_lives_only_in_release_json', () => {
  for (const path of globSync('src/**/*')) {
    if (path === 'src/data/release.json' || !statSync(path).isFile()) continue;
    const content = readFileSync(path, 'utf8');
    for (const literal of [release.version, release.archive, release.sha256]) {
      assert.ok(!content.includes(literal), path);
    }
  }
});

test('the_tour_links_to_setup_for_each_agent_and_the_demonstrated_workflows', () => {
  const links = topics.flatMap(topic => elements(topicPage(topic), 'a').map(a => attr(a, 'href')));
  for (const guide of ['agents/#claude-code', 'agents/#codex', 'agents/#antigravity',
    'agents/#the-activity-panel', 'agents-in-worktrees/', 'workspaces/#git-tabs',
    'keep-terminals-running/', 'install/', 'getting-started/', 'workspaces/#window-modes',
    'workspaces/#find-your-way-around', 'keyboard/#remapping', 'settings/#tabs', 'settings/#menus',
    'inline-images/']) {
    assert.ok(links.includes(BASE + 'docs/' + guide), guide);
  }
});

test('the_source_install_example_uses_the_public_checkout', () => {
  const install = elements(page, 'section').find(s => attr(s, 'id') === 'install');
  assert.ok(install);
  assert.equal(text(elements(install, 'pre')[0]), 'git clone ' + REPO_URL + '.git\ncd witty\nscripts/install.sh\nwitty');
});

test('the_terminal_page_links_the_measurement_and_the_later_resize_support', () => {
  const links = elements(topicPage('terminal'), 'a').map(a => attr(a, 'href'));
  assert.ok(links.includes(REPO_URL + '/blob/main/docs/engineering/terminal-ninja.md'));
  assert.ok(links.includes(REPO_URL + '/blob/main/crates/witty-vt/tests/sequences/size_reports.rs'));
});

test('single_window_keeps_project_context_visible_across_workspaces', () => {
  const [first] = elements(page, 'article');
  const copy = text(first) + ' ' + attr(elements(first, 'img')[0], 'alt');
  for (const term of ['Single window', 'tabs', 'panes', 'Harbor', 'Storefront', 'Docs']) {
    assert.ok(copy.includes(term), term);
  }
});

test('the_tour_distinguishes_live_crash_protection_from_resuming_after_reboot', () => {
  for (const topic of ['overview', 'terminal']) {
    const point = elements(topicPage(topic), 'article').find(a => /crash.*reboot/i.test(text(a)));
    assert.ok(point, topic);
    assert.match(text(point), /resume/i);
    const [img] = elements(point, 'img');
    assert.match(attr(img, 'alt'), /fresh shells/i);
    const guide = elements(elements(point, 'figcaption')[0], 'a')[0];
    assert.equal(attr(guide, 'href'), BASE + 'docs/workspaces/#after-a-crash-a-reboot-or-an-upgrade');
  }
  const terminal = text(elements(topicPage('terminal'), 'main')[0]);
  assert.match(terminal, /Linux.*witty-keeper/i);
  assert.match(terminal, /choose.*Claude Code.*Codex/i);
});

test('git_shows_the_workflow_and_indexes_the_other_tools', () => {
  const view = topicPage('git');
  const copy = text(elements(view, 'main')[0]).toLowerCase();
  for (const word of ['merge', 'interactive rebase', 'stage', 'hunks', 'file browser', 'worktree',
    'blame', 'conflicts', 'cherry-pick', 'stash', 'reflog', 'bisect', 'patch', 'submodule',
    'git lfs', 'github', 'gitlab', 'pull requests']) {
    assert.ok(copy.includes(word), word);
  }
  const previews = elements(view, 'img').map(i => attr(i, 'src'));
  for (const name of ['history', 'stage', 'rebase', 'merge', 'files']) {
    assert.ok(previews.includes(BASE + 'shots/' + name + '-wide.webp'), name);
  }
});

test('the_layout_examples_pair_named_captures', () => {
  for (const [topic, id, labels] of [
    ['overview', 'light', ['Both at the top', 'Both at the bottom']],
    ['controls', 'wrap', ['Wrap', 'Scroll']],
    ['controls', 'bottom', ['Menu above', 'Tabs above']],
  ]) {
    const point = elements(topicPage(topic), 'article').find(a => attr(elements(a, 'input')[0], 'id') === id);
    assert.ok(point, id);
    const figure = elements(point, 'figure')[0];
    assert.equal(elements(figure, 'picture').length, 2);
    for (const label of labels) assert.ok(text(figure).includes(label), label);
  }
});

test('messaging_is_presented_as_a_launch_feature_in_copy_and_art', () => {
  const view = topicPage('agents');
  const copy = text(elements(view, 'main')[0]) + readFileSync('dist/diagrams/messaging.svg', 'utf8');
  assert.doesNotMatch(copy, /in development|proposed|will be able to|follow progress/i);
  assert.match(copy, /Claude Code.*Codex/i);
});
