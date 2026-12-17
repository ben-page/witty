// @ts-check
import { copyFileSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { fromMarkdown } from 'mdast-util-from-markdown';
import { sidebar } from '../sidebar.mjs';
import { checkGuides, guidePage, toMarkdownFile } from '../src/lib/guides.mjs';
import { walk } from '../src/lib/guide-links.mjs';

process.chdir(import.meta.dirname + '/..');
try {
  const files = readdirSync('../docs/user').filter(name => name.endsWith('.md'));
  const pages = new Map(files.map(file => {
    const name = file.slice(0, -3);
    return [name, guidePage(readFileSync('../docs/user/' + file, 'utf8'), name)];
  }));
  const index = pages.get('README');
  if (!index) throw new Error('Missing docs/user/README.md');
  const nodes = [...walk(fromMarkdown(index.body))];
  const refs = new Set(nodes.filter(node => node.type === 'linkReference').map(node => node.identifier));
  const links = nodes.flatMap(node =>
    node.type === 'link' || (node.type === 'definition' && refs.has(node.identifier)) ? [node.url] : []);
  const problems = checkGuides([...pages.keys()], sidebar, links);
  if (problems.length) throw new Error(problems.join('\n'));

  rmSync('src/content/docs', { recursive: true, force: true });
  mkdirSync('src/content/docs/docs', { recursive: true });
  for (const [name, page] of pages) {
    const slug = name === 'README' ? 'index' : name;
    writeFileSync(`src/content/docs/docs/${slug}.md`, toMarkdownFile(page));
  }
  mkdirSync('public', { recursive: true });
  mkdirSync('src/assets', { recursive: true });
  copyFileSync('../assets/icons/witty.svg', 'public/favicon.svg');
  copyFileSync('../assets/icons/witty.svg', 'src/assets/witty.svg');
  copyFileSync('node_modules/@fontsource-variable/inter/LICENSE', 'public/inter-OFL.txt');
} catch (error) {
  console.error(error instanceof Error ? error.message : error);
  process.exitCode = 1;
}
