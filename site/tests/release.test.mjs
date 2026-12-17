import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { validateRelease, isPlaceholder, downloadUrl, sumUrl, folderName, sizeLabel } from '../src/lib/release.mjs';

const real = {
  version: '0.1.0-preview.1',
  label: 'preview 1',
  tag: 'v0.1.0-preview.1',
  archive: 'witty-0.1.0-preview.1-x86_64-linux.tar.xz',
  size: 9123456,
  sha256: 'a'.repeat(64),
};

test('the_placeholder_is_valid_and_marked', () => {
  assert.ok(isPlaceholder(validateRelease({ ...real, placeholder: true })));
});

test('the_site_release_is_valid', () => {
  const path = new URL('../src/data/release.json', import.meta.url);
  validateRelease(JSON.parse(readFileSync(path, 'utf8')));
});

test('a_real_release_gives_its_download_url', () => {
  const release = validateRelease(real);
  const url = 'https://github.com/ben-page/witty/releases/download/v0.1.0-preview.1/witty-0.1.0-preview.1-x86_64-linux.tar.xz';
  assert.equal(isPlaceholder(release), false);
  assert.equal(downloadUrl(release), url);
  assert.equal(sumUrl(release), url + '.sha256');
  assert.equal(folderName(release), 'witty-0.1.0-preview.1-x86_64-linux');
  assert.equal(sizeLabel(release), '9.1 MB');
});

test('each_bad_field_is_named', () => {
  for (const [field, value] of [
    ['sha256', undefined], ['sha256', 'A'.repeat(64)], ['sha256', '1'.repeat(63)],
    ['size', 0], ['size', '9.1 MB'], ['size', 0.5], ['archive', 'other.tar.xz'],
    ['extra', true], ['placeholder', false], ['tag', 'other'], ['version', ''], ['label', ' '],
  ]) {
    const bad = { ...real, [field]: value };
    if (value === undefined) delete bad[field];
    assert.throws(() => validateRelease(bad), new RegExp(field));
  }
});

test('a_tag_with_a_plus_is_escaped', () => {
  const version = '1.0+build';
  const release = validateRelease({
    ...real, version, tag: 'v' + version, archive: `witty-${version}-x86_64-linux.tar.xz`,
  });
  assert.match(downloadUrl(release), /\/v1.0%2Bbuild\/witty-1.0%2Bbuild-/);
});
