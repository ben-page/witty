import assert from 'node:assert/strict';
import test from 'node:test';
import { resolve } from 'node:path';
import { rewriteGuideLink, remarkGuideLinks } from '../src/lib/guide-links.mjs';

const options = {
  guides: ['install'], repoRoot: resolve('..'), base: '/test/', repoUrl: 'https://example.org/project',
};
const rewrite = url => rewriteGuideLink(url, options);
const transform = tree => remarkGuideLinks(options)(tree, { path: 'intro.md' });

test('guide_links_keep_their_fragment', () => {
  for (const url of ['install.md', './install.md']) assert.equal(rewrite(url), '/test/docs/install/');
  assert.equal(rewrite('install.md#a'), '/test/docs/install/#a');
});

test('readme_is_the_index', () => {
  assert.equal(rewrite('README.md'), '/test/docs/');
  assert.equal(rewrite('README.md#a'), '/test/docs/#a');
});

test('repo_links_point_to_main', () => {
  assert.equal(rewrite('../../Cargo.toml#workspace'), options.repoUrl + '/blob/main/Cargo.toml#workspace');
});

test('fragments_and_external_links_are_unchanged', () => {
  for (const url of ['#a', 'https://example.org', 'http://example.org', 'mailto:a@example.org']) {
    assert.equal(rewrite(url), url);
  }
});

test('a_missing_guide_names_the_link_and_its_file', () => {
  assert.throws(() => transform({ type: 'link', url: 'missing.md' }), /intro\.md.*missing\.md/);
});

test('a_missing_repo_file_is_refused', () => {
  assert.throws(() => rewrite('../../nope.txt'), /nope\.txt/);
  assert.throws(() => rewrite('../../../outside'), /outside/);
});

test('relative_images_are_refused', () => {
  assert.throws(() => rewrite('../../assets/icons/witty.svg'), /image/i);
  assert.throws(() => transform({ type: 'image', url: 'install.md' }), /image/i);
});

test('links_in_code_are_untouched', () => {
  const link = { type: 'link', url: 'install.md' };
  const definition = { type: 'definition', url: 'install.md' };
  const inline = { type: 'inlineCode', value: '[x](install.md)' };
  const block = { type: 'code', value: '[x](install.md)' };
  transform({ type: 'root', children: [{ type: 'paragraph', children: [link, inline] }, block, definition] });
  for (const node of [link, definition]) assert.equal(node.url, '/test/docs/install/');
  for (const node of [inline, block]) assert.equal(node.value, '[x](install.md)');
});
