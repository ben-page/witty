// @ts-check
import { fromMarkdown } from 'mdast-util-from-markdown';
import { toString } from 'mdast-util-to-string';
import { REPO_URL } from '../../site.config.mjs';
import { walk } from './guide-links.mjs';

/** @param {string} markdown @param {string} name */
export function guidePage(markdown, name) {
  const tree = fromMarkdown(markdown);
  const [first, ...blocks] = tree.children;
  if (first?.type !== 'heading' || first.depth !== 1 || first.position?.start.line !== 1 ||
      first.position.end.line !== 1 || !toString(first).trim()) {
    throw new Error(`${name}.md must start with an H1`);
  }
  const title = toString(first);
  const paragraph = blocks.find(node => node.type === 'paragraph');
  // The index starts with a list of guide links and has no opening paragraph.
  const summary = paragraph ? toString(paragraph) :
    [...walk(tree)].filter(node => node.type === 'link').map(node => toString(node)).join(', ');
  let description = (summary || title).replace(/\s+/g, ' ').trim();
  if (description.length > 160) {
    const boundary = description.lastIndexOf(' ', 159);
    description = boundary < 0 ? '…' : description.slice(0, boundary) + '…';
  }
  const editUrl = `${REPO_URL}/edit/main/docs/user/${name}.md`;
  const body = markdown.slice(first.position.end.offset).replace(/^\r?\n/, '');
  return { frontmatter: { title, description, editUrl }, body };
}

/** @param {ReturnType<typeof guidePage>} page */
export function toMarkdownFile({ frontmatter, body }) {
  const lines = Object.entries(frontmatter).map(([key, value]) => `${key}: ${JSON.stringify(value)}`);
  return ['---', ...lines, '---', body].join('\n');
}

/** @param {string[]} names @param {{items: {slug: string}[]}[]} sidebar @param {string[]} readmeLinks */
export function checkGuides(names, sidebar, readmeLinks) {
  const problems = [];
  const slugs = sidebar.flatMap(group => group.items.map(item => item.slug));
  const links = readmeLinks.map(url => url.split('#')[0].replace(/^\.\//, ''));
  const guides = names.filter(name => name !== 'README');
  for (const name of guides) {
    if (slugs.filter(slug => slug === 'docs/' + name).length !== 1) {
      problems.push(`${name}.md must appear exactly once in the sidebar`);
    }
    if (!links.includes(name + '.md')) problems.push(`${name}.md is missing from README.md`);
  }
  for (const slug of slugs) {
    if (!guides.some(name => slug === 'docs/' + name)) problems.push(`${slug} has no guide`);
  }
  return problems;
}
