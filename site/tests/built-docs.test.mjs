import assert from 'node:assert/strict';
import test from 'node:test';
import { readdirSync, readFileSync, existsSync } from 'node:fs';
import { REPO_URL } from '../site.config.mjs';
import { guidePage } from '../src/lib/guides.mjs';

const files = readdirSync('../docs/user').filter(file => file.endsWith('.md'));
const html = slug => readFileSync(`dist/docs/${slug}/index.html`, 'utf8');

test('every_guide_has_a_page', () => {
  for (const file of files) {
    const name = file.slice(0, -3);
    const page = html(name === 'README' ? '' : name);
    const { title } = guidePage(readFileSync('../docs/user/' + file, 'utf8'), name).frontmatter;
    assert.ok(page.includes('<title>' + title), file);
  }
});

test('every_guide_page_links_to_its_source_for_editing', () => {
  for (const file of files) {
    const page = html(file === 'README.md' ? '' : file.slice(0, -3));
    assert.ok(page.includes(`href="${REPO_URL}/edit/main/docs/user/${file}"`), file);
  }
});

test('existing_guide_anchors_resolve', () => {
  assert.match(html('settings'), /id="tabs"/);
  assert.match(html('notifications-and-tray'), /id="when-configtoml-has-an-error"/);
  assert.match(html('workspaces'), /id="what-upgrade-does"/);
});

test('search_and_sitemap_are_built', () => {
  assert.ok(existsSync('dist/pagefind/pagefind.js'));
  assert.ok(existsSync('dist/sitemap-index.xml'));
});

test('the_404_page_exists', () => {
  assert.ok(existsSync('dist/404.html'));
});
