import assert from 'node:assert/strict';
import test from 'node:test';
import { globSync, readFileSync, statSync } from 'node:fs';
import { parse } from 'parse5';
import { attr, elements, text } from './html.mjs';
import { BASE, REPO_URL } from '../site.config.mjs';
import release from '../src/data/release.json' with { type: 'json' };
import shots from '../src/data/shots.json' with { type: 'json' };

const page = parse(readFileSync('dist/index.html', 'utf8'));
const states = shots.filter(s => s.narrow);
const panels = elements(page, 'figure').flatMap(f => elements(f, 'picture'));

test('the_landing_page_offers_only_available_downloads', () => {
  const links = elements(page, 'a');
  assert.ok(links.some(a => attr(a, 'href') === REPO_URL && text(a) === 'View on GitHub'));
  const soon = elements(page, 'span').filter(s => text(s).trim() === 'Coming soon');
  if (release.placeholder) {
    assert.equal(soon.length, 1);
    assert.ok(!links.some(a => attr(a, 'href')?.includes('/download/') || text(a).includes('Coming soon')));
    return;
  }
  assert.equal(soon.length, 0);
  const amber = links.filter(a => attr(a, 'class')?.split(' ').includes('amber'));
  assert.equal(amber.length, 1);
  assert.equal(attr(amber[0], 'href'), BASE + 'download/');
  assert.equal(text(amber[0]).trim(), 'Download ' + release.label);
});

test('four_state_buttons_the_first_pressed', () => {
  const buttons = elements(page, 'button');
  assert.deepEqual(buttons.map(b => attr(b, 'aria-pressed')), ['true', 'false', 'false', 'false']);
  assert.equal(attr(elements(page, 'figure')[0], 'id'), 'stage');
  for (const button of buttons) {
    assert.equal(attr(button, 'type'), 'button');
    assert.equal(attr(button, 'aria-controls'), 'stage');
  }
});

test('the_first_picture_needs_no_script', () => {
  assert.equal(panels.length, 4);
  panels.forEach((p, i) => {
    const [img] = elements(p, 'img');
    assert.equal(attr(p, 'hidden') !== undefined, i > 0);
    assert.equal(attr(img, 'src'), i ? undefined : BASE + states[i].wide.file);
    if (i) assert.equal(attr(img, 'data-src'), BASE + states[i].wide.file);
  });
});

test('every_picture_has_its_own_description', () => {
  const descriptions = panels.map(p => attr(elements(p, 'img')[0], 'alt')?.trim());
  assert.equal(new Set(descriptions.filter(Boolean)).size, 4);
});

test('every_state_has_a_narrow_crop', () => {
  assert.equal(panels.length, 4);
  panels.forEach((p, i) => {
    const [source] = elements(p, 'source');
    assert.equal(attr(source, 'media'), '(max-width: 640px)');
    assert.equal(attr(source, i ? 'data-srcset' : 'srcset'), BASE + states[i].narrow.file);
    if (i) assert.equal(attr(source, 'srcset'), undefined);
  });
});

test('the_footer_says_what_the_spec_requires', () => {
  const [footer] = elements(page, 'footer');
  assert.ok(footer);
  const copy = text(footer).replace(/\s+/g, ' ');
  assert.ok(copy.includes('Witty is free and open source, under the MIT or Apache-2.0 licence.'));
  assert.ok(copy.includes('Windows and macOS are planned.'));
  assert.ok(copy.includes('Claude Code is a product of Anthropic. Witty is not affiliated with Anthropic.'));
  assert.deepEqual(Object.fromEntries(elements(footer, 'a').map(a => [text(a), attr(a, 'href')])), {
    Issues: REPO_URL + '/issues', 'Security policy': REPO_URL + '/blob/main/SECURITY.md', Docs: BASE + 'docs/',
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
