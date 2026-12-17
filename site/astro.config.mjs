// @ts-check
import { readdirSync } from 'node:fs';
import { resolve } from 'node:path';
import { unified } from '@astrojs/markdown-remark';
import starlight from '@astrojs/starlight';
import { defineConfig } from 'astro/config';
import { SITE, BASE, REPO_URL } from './site.config.mjs';
import { sidebar } from './sidebar.mjs';
import { remarkGuideLinks } from './src/lib/guide-links.mjs';

const repoRoot = resolve(import.meta.dirname, '..');
const guides = readdirSync(repoRoot + '/docs/user').filter(file => file.endsWith('.md')).map(file => file.slice(0, -3));

export default defineConfig({
  site: SITE,
  base: BASE,
  trailingSlash: 'always',
  markdown: {
    processor: unified({
      remarkPlugins: [[remarkGuideLinks, { guides, repoRoot, base: BASE, repoUrl: REPO_URL }]],
    }),
  },
  integrations: [
    starlight({
      title: 'Witty',
      logo: { src: './src/assets/witty.svg' },
      favicon: '/favicon.svg',
      social: [{ icon: 'github', label: 'GitHub', href: REPO_URL }],
      sidebar,
      customCss: ['@fontsource-variable/inter', './src/styles/starlight.css'],
      head: [{ tag: 'meta', attrs: { property: 'og:image', content: SITE + BASE + 'social.png' } }],
    }),
  ],
});
