// @ts-check
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { parse, serialize } from 'parse5';
import { parse as parseCss, walk } from 'css-tree';
import { BASE, SITE } from '../site.config.mjs';

/** @typedef {{file: string, url: string, kind: 'link' | 'asset' | 'metadata' | 'css'}} Reference */

/** @param {import('parse5').DefaultTreeAdapterTypes.Node} node
 * @returns {Generator<{element: import('parse5').DefaultTreeAdapterTypes.Element, inTemplate: boolean}>} */
function* elements(node, inTemplate = false) {
  if ('tagName' in node) yield { element: node, inTemplate };
  if ('content' in node) yield* elements(node.content, true);
  if ('childNodes' in node) {
    for (const child of node.childNodes) yield* elements(child, inTemplate);
  }
}

/** Extract URLs using HTML's srcset tokenization, without validating descriptors.
 * @param {string} value */
function* srcsetUrls(value) {
  const whitespace = /[\t\n\f\r ]/;
  let i = 0;
  while (i < value.length) {
    while (i < value.length && (value[i] === ',' || whitespace.test(value[i]))) i++;
    const start = i;
    while (i < value.length && !whitespace.test(value[i])) i++;
    if (i === start) break;

    // Only trailing commas end a URL token before its descriptors.
    const token = value.slice(start, i);
    yield token.replace(/,+$/, '');
    if (token.endsWith(',')) continue;

    let inParens = false;
    while (i < value.length) {
      const char = value[i++];
      if (char === '(') inParens = true;
      if (char === ')') inParens = false;
      if (char === ',' && !inParens) break;
    }
  }
}

/** @param {string} source @param {string} file @param {Reference[]} refs */
function cssLinks(source, file, refs, context = 'stylesheet') {
  walk(parseCss(source, { context, parseCustomProperty: true }), function (node) {
    if (node.type === 'Url' || (node.type === 'String' && this.atrule?.name.toLowerCase() === 'import')) {
      refs.push({ file, url: node.value, kind: 'css' });
    }
  });
}

/** @param {string} source @param {string} file @param {Reference[]} refs */
function htmlLinks(source, file, refs) {
  const ids = new Set();
  for (const { element, inTemplate } of elements(parse(source))) {
    const { tagName, attrs } = element;
    if (tagName === 'style') cssLinks(serialize(element), file, refs);
    for (const { name, value } of attrs) {
      if (name === 'id' && !inTemplate) ids.add(value);
      if (name === 'style') cssLinks(value, file, refs, 'declarationList');
      if (name === 'href') {
        const navigation = tagName === 'a' || tagName === 'area';
        const metadata = tagName === 'link' && attrs.some(attr =>
          attr.name === 'rel' && /^(canonical|alternate|sitemap)$/i.test(attr.value));
        refs.push({ file, url: value, kind: navigation ? 'link' : metadata ? 'metadata' : 'asset' });
      }
      if (['src', 'data-src', 'poster'].includes(name) || (tagName === 'object' && name === 'data')) {
        refs.push({ file, url: value, kind: 'asset' });
      }
      if (['srcset', 'data-srcset', 'imagesrcset'].includes(name)) {
        for (const url of srcsetUrls(value)) refs.push({ file, url, kind: 'asset' });
      }
    }
  }
  return ids;
}

/** @param {Reference} ref @param {string} base @param {Set<string>} files
 * @param {Map<string, Set<string>>} pages */
function problem({ file, url, kind }, base, files, pages) {
  const raw = url.trim();
  if (/^data:/i.test(raw)) return;
  if (kind === 'link' && /^(https?:|mailto:)/i.test(raw)) return;
  const metadata = kind === 'metadata' && raw.startsWith(SITE + base);
  if (kind === 'css' && !/^(?:https?:|\/\/)/i.test(raw)) return;
  if (!metadata && !raw.startsWith(base) && !raw.startsWith('#')) return 'remote asset or missing base';

  const target = new URL(raw, SITE + base + file);
  if (target.origin !== SITE || !target.pathname.startsWith(base)) return 'outside base';
  const path = decodeURIComponent(target.pathname.slice(base.length));
  // Starlight emits /404/ as the canonical URL for Astro's standalone 404.html.
  const errorPage = metadata && file === '404.html' && path === '404/';
  const key = errorPage ? file : files.has(path) ? path : join(path, 'index.html');
  if (!files.has(key)) return 'missing file';
  const id = decodeURIComponent(target.hash.slice(1));
  if (id && !pages.get(key)?.has(id)) return 'missing anchor';
}

/** @param {string} distDir @param {string} base @returns {string[]} */
export function checkLinks(distDir, base) {
  const files = new Set();
  const pages = new Map();
  /** @type {Reference[]} */
  const refs = [];
  for (const entry of readdirSync(distDir, { recursive: true, withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const path = join(entry.parentPath, entry.name);
    const file = relative(distDir, path);
    files.add(file);
    if (file.endsWith('.html')) pages.set(file, htmlLinks(readFileSync(path, 'utf8'), file, refs));
    if (file.endsWith('.css')) cssLinks(readFileSync(path, 'utf8'), file, refs);
  }

  const errors = [];
  for (const ref of refs) {
    try {
      const reason = problem(ref, base, files, pages);
      if (reason) errors.push(`${ref.file}: ${reason}: ${ref.url}`);
    } catch {
      errors.push(`${ref.file}: invalid URL: ${ref.url}`);
    }
  }
  return errors;
}

if (import.meta.main) {
  const errors = checkLinks(process.argv[2], BASE);
  for (const error of errors) console.error(error);
  if (errors.length) process.exitCode = 1;
}
