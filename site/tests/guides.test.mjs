import assert from 'node:assert/strict';
import test from 'node:test';
import { parseFrontmatter } from '@astrojs/markdown-remark';
import { guidePage, toMarkdownFile, checkGuides } from '../src/lib/guides.mjs';
import { REPO_URL } from '../site.config.mjs';

test('the_title_is_the_h1', () => {
  const page = guidePage('# `[tabs]` and *more*\n\nText\n', 'tabs');
  assert.equal(page.frontmatter.title, '[tabs] and more');
  assert.equal(page.body, '\nText\n');
});

test('a_file_without_an_h1_is_refused', () => {
  for (const source of ['## Title', '\n# Title', 'text\n# Title']) {
    assert.throws(() => guidePage(source, 'oops'), /oops\.md/);
  }
});

test('the_description_is_the_first_paragraph_as_text', () => {
  const describe = text => guidePage('# Heading\n\n' + text, 'example').frontmatter.description;
  assert.equal(describe('[Open](a.md) the\n`file`.\n\nNext'), 'Open the file.');
  assert.equal(describe('words '.repeat(50)), 'words '.repeat(26).trim() + '…');
  assert.match(describe('- [First](first.md)\n- [Second](second.md)'), /First.*Second/);
});

test('a_title_with_quotes_and_a_colon_is_valid_yaml', () => {
  const page = guidePage('# A: "b"\n\nA: "b"', 'a');
  assert.equal(parseFrontmatter(toMarkdownFile(page)).frontmatter.title, 'A: "b"');
});

test('the_edit_link_names_the_source_file', () => {
  assert.equal(guidePage('# Index', 'README').frontmatter.editUrl,
    REPO_URL + '/edit/main/docs/user/README.md');
});

test('a_guide_missing_from_the_sidebar_or_readme_is_reported', () => {
  const items = [{ slug: 'docs/a' }, { slug: 'docs/a' }, { slug: 'docs/x' }];
  const errors = checkGuides(['a', 'b'], [{ label: 'Guides', items }], ['b.md']);
  assert.equal(errors.length, 4);
  for (const message of [/a\.md.*sidebar/i, /b\.md.*sidebar/i, /a\.md.*README/, /docs\/x/]) {
    assert.match(errors.join('\n'), message);
  }
});

test('a_description_with_no_complete_word_that_fits_is_an_ellipsis', () => {
  const word = '😀'.repeat(161);
  assert.equal(guidePage('# Heading\n\n' + word, 'long').frontmatter.description, '…');
});

test('the_readme_is_published_at_the_docs_index_only', () => {
  const names = ['README', 'install'];
  const items = [{ slug: 'docs/install' }, { slug: 'docs/README' }];
  const errors = checkGuides(names, [{ label: 'Guides', items }], ['install.md']);
  assert.equal(errors.length, 1);
  assert.match(errors[0], /docs\/README/);
});
