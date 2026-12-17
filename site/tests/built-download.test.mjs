import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { closeSync, copyFileSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { parse } from 'parse5';
import { BASE, REPO_URL } from '../site.config.mjs';
import release from '../src/data/release.json' with { type: 'json' };
import { downloadUrl, folderName, sizeLabel, sumUrl } from '../src/lib/release.mjs';

const page = parse(readFileSync('dist/download/index.html', 'utf8'));
function elements(root, tag) {
  return (root.childNodes ?? []).flatMap(child =>
    child.tagName === tag ? [child] : elements(child, tag));
}
const attr = (node, name) => node.attrs.find(a => a.name === name)?.value;
const text = node => node.value ?? node.childNodes.map(text).join('');
const [main] = elements(page, 'main');
const links = elements(main, 'a').map(a => attr(a, 'href'));

test('the_button_downloads_the_tagged_archive', () => {
  const amber = elements(page, 'a').filter(a => attr(a, 'class')?.split(' ').includes('amber'));
  assert.equal(amber.length, 1);
  assert.equal(attr(amber[0], 'href'), downloadUrl(release));
  assert.equal(text(elements(main, 'h1')[0]), 'Download Witty ' + release.label);
});

test('the_sum_and_size_come_from_release_json', () => {
  assert.ok(elements(main, 'code').some(c => text(c) === release.sha256));
  assert.ok(links.includes(sumUrl(release)));
  assert.ok(text(main).includes(sizeLabel(release) + ' · x86-64'));
  assert.ok(text(main).includes(release.archive));
});

test('the_commands_name_the_archive_and_folder', () => {
  assert.deepEqual(elements(main, 'pre').map(text), [
    [`sha256sum -c ${release.archive}.sha256`, `tar xf ${release.archive}`,
      `cd ${folderName(release)}`, './install.sh'].join('\n'),
    './install.sh --uninstall',
  ]);
});

test('a_placeholder_says_so', () => {
  const notice = 'Placeholder: there is no release yet.';
  if (release.placeholder) assert.ok(text(main).trimStart().startsWith(notice));
  else assert.ok(!text(main).includes(notice));
});

test('only_listed_distributions_are_named', () => {
  const systems = JSON.parse(readFileSync('src/data/systems.json', 'utf8'));
  const list = new Intl.ListFormat('en', { type: 'disjunction' }).format(systems.passed);
  assert.deepEqual(elements(main, 'li').map(text), [
    list + ' or newer', 'A Wayland or X11 session', 'A Vulkan or OpenGL driver',
  ]);
});

test('download_sections_link_to_issues_and_build_instructions', () => {
  assert.deepEqual(elements(main, 'h2').map(text), [
    'Install', 'What it needs', 'What a preview means', 'Uninstall', 'Build from source',
  ]);
  assert.ok(links.includes(REPO_URL + '/issues'));
  assert.ok(links.includes(BASE + 'docs/install/'));
});

test('a_real_release_with_placeholder_systems_is_refused', t => {
  const cwd = mkdtempSync(join(tmpdir(), 'witty-release-'));
  t.after(() => rmSync(cwd, { recursive: true }));
  for (const dir of ['scripts', 'src/lib', 'src/data']) mkdirSync(join(cwd, dir), { recursive: true });
  for (const file of ['site.config.mjs', 'scripts/release-state.mjs', 'src/lib/release.mjs']) {
    copyFileSync(file, join(cwd, file));
  }
  function state(placeholder, systemsPlaceholder) {
    writeFileSync(join(cwd, 'src/data/release.json'), JSON.stringify({ ...release, placeholder }));
    writeFileSync(join(cwd, 'src/data/systems.json'), JSON.stringify({
      placeholder: systemsPlaceholder, passed: ['Fedora'],
    }));
    // Use a file so the check also runs in sandboxes that deny socket pairs.
    const log = join(cwd, 'result');
    const fd = openSync(log, 'w');
    try {
      const result = spawnSync(process.execPath, ['scripts/release-state.mjs'], {
        cwd, stdio: ['ignore', fd, fd],
      });
      assert.ifError(result.error);
      return { status: result.status, output: readFileSync(log, 'utf8').trim() };
    } finally {
      closeSync(fd);
    }
  }
  const refused = state(undefined, true);
  assert.equal(refused.status, 1);
  assert.match(refused.output, /systems\.json/);
  assert.deepEqual(state(true, true), { status: 0, output: 'placeholder' });
  assert.deepEqual(state(undefined, undefined), { status: 0, output: 'real ' + downloadUrl(release) });
});
