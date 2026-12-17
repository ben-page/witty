// @ts-check
import { existsSync } from 'node:fs';
import { join, posix } from 'node:path';

/** @typedef {import('mdast').Nodes} Node */
/** @typedef {{guides: string[], repoRoot: string, base: string, repoUrl: string}} Options */

/** @param {Node} node @returns {Generator<Node>} */
export function* walk(node) {
  yield node;
  if ('children' in node) {
    for (const child of node.children) yield* walk(child);
  }
}

/** @param {string} url @param {Options} options */
export function rewriteGuideLink(url, { guides, repoRoot, base, repoUrl }) {
  if (/^(#|https?:|mailto:)/i.test(url)) return url;
  const path = url.split('#')[0];
  const fragment = url.slice(path.length);
  if (/\.(png|gif|jpe?g|webp|avif|svg)$/i.test(path)) throw new Error('Relative image: ' + url);
  const target = posix.join('docs/user', path);
  if (target.startsWith('docs/user/')) {
    if (target === 'docs/user/README.md') return base + 'docs/' + fragment;
    const name = guides.find(name => target === `docs/user/${name}.md`);
    if (name) return `${base}docs/${name}/${fragment}`;
    throw new Error('Missing guide: ' + url);
  }
  if (target === '..' || target.startsWith('../') || !existsSync(join(repoRoot, target))) {
    throw new Error('Missing repository file: ' + url);
  }
  return `${repoUrl}/blob/main/${target}${fragment}`;
}

/** @param {Options} options */
export function remarkGuideLinks(options) {
  /** @param {Node} tree @param {{path: string}} file */
  return (tree, file) => {
    const images = new Set([...walk(tree)].filter(node => node.type === 'imageReference').map(node => node.identifier));
    try {
      for (const node of walk(tree)) {
        if (node.type === 'image' || (node.type === 'definition' && images.has(node.identifier))) {
          if (!/^https?:/i.test(node.url)) throw new Error('Relative image: ' + node.url);
        } else if (node.type === 'link' || node.type === 'definition') {
          node.url = rewriteGuideLink(node.url, options);
        }
      }
    } catch (error) {
      throw new Error(`${file.path}: ${error}`, { cause: error });
    }
  };
}
