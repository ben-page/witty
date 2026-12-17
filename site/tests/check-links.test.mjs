import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { checkLinks } from '../scripts/check-links.mjs';
import { SITE, BASE } from '../site.config.mjs';

function check(t, html, css = '') {
  const dist = mkdtempSync(join(tmpdir(), 'witty-dist-'));
  t.after(() => rmSync(dist, { recursive: true }));
  mkdirSync(join(dist, 'docs'));
  writeFileSync(join(dist, 'index.html'), html);
  writeFileSync(join(dist, 'docs/index.html'), '<h1 id="tabs">Tabs</h1>');
  writeFileSync(join(dist, 'styles.css'), css);
  writeFileSync(join(dist, 'shot.webp'), '');
  writeFileSync(join(dist, 'chart,large.webp'), '');
  return checkLinks(dist, BASE);
}

test('a_missing_page_is_reported', t => {
  assert.match(check(t, '<a href="/witty/missing/">').join(), /missing\//);
});

test('a_missing_anchor_is_reported', t => {
  const errors = check(t, '<a href="/witty/docs/#gone"></a><a href="#absent">').join();
  assert.match(errors, /#gone/);
  assert.match(errors, /#absent/);
});

test('a_root_link_without_the_base_is_reported', t => {
  assert.match(check(t, '<a href="/docs/">').join(), /\/docs\//);
});

test('a_remote_script_or_font_is_reported', t => {
  const errors = check(t, `
    <script src="https://example.org/script.js"></script>
    <link href="//example.org/theme.css" rel="stylesheet">
    <style>@import "https://example.org/inline.css";</style>
    <div style="background:url(//example.org/bg.jpg)"></div>
    <img srcset="/witty/shot.webp 1x, https://example.org/large.webp 2x">
    <img data-src="/witty/lost.webp" data-srcset="//example.org/wide.webp 2x">
  `, '@font-face{src:url("https://example.org/font.woff2")}').join();
  for (const file of ['script.js', 'theme.css', 'inline.css', 'bg.jpg', 'large.webp', 'lost.webp', 'wide.webp', 'font.woff2']) {
    assert.ok(errors.includes(file), file);
  }
});

test('links_to_other_sites_and_good_links_pass', t => {
  assert.deepEqual(check(t, `
    <link rel="canonical" href="${SITE}${BASE}">
    <a href="https://example.org/#there">Away</a>
    <a href="#here" id="here">Here</a>
    <a href="/witty/docs/?q=x#%74abs">Tabs</a>
    <img srcset="data:image/png;base64,AA 1x, /witty/shot.webp 2x">
    <script>const example = '<img src="/bad">';</script>
  `), []);
});

test('starlight_404_canonical_resolves_only_on_the_error_page', t => {
  const dist = mkdtempSync(join(tmpdir(), 'witty-404-'));
  t.after(() => rmSync(dist, { recursive: true }));
  writeFileSync(join(dist, '404.html'), `<link rel="canonical" href="${SITE}${BASE}404/">`);
  assert.deepEqual(checkLinks(dist, BASE), []);
  writeFileSync(join(dist, 'index.html'), `<a href="${BASE}404/">Error</a>`);
  assert.match(checkLinks(dist, BASE).join(), /index.html.*404\//);
});

test('every_srcset_candidate_is_checked', t => {
  const errors = check(t, '<img srcset="/witty/small.webp 1x,/witty/large.webp 2x">').join();
  assert.match(errors, /small.webp/);
  assert.match(errors, /large.webp/);
});

test('template_contents_are_not_document_anchors', t => {
  const errors = check(t, `
    <a href="#install">Install</a>
    <template><section><h2 id="install">Install</h2><img src="/witty/missing.webp"></section></template>
  `).join();
  assert.match(errors, /#install/);
  assert.match(errors, /missing.webp/);
});

test('commas_inside_srcset_urls_are_preserved', t => {
  assert.deepEqual(check(t, '<img srcset="/witty/shot.webp, /witty/chart,large.webp 2x">'), []);
});
