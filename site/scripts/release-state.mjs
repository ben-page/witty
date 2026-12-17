// @ts-check
import { readFileSync } from 'node:fs';
import { validateRelease, isPlaceholder, downloadUrl } from '../src/lib/release.mjs';

try {
  const file = new URL('../src/data/release.json', import.meta.url);
  const release = validateRelease(JSON.parse(readFileSync(file, 'utf8')));
  const systems = new URL('../src/data/systems.json', import.meta.url);
  if (!isPlaceholder(release) && JSON.parse(readFileSync(systems, 'utf8')).placeholder) {
    throw new Error('Replace the placeholder in systems.json before publishing a release');
  }
  console.log(isPlaceholder(release) ? 'placeholder' : `real ${downloadUrl(release)}`);
} catch (error) {
  console.error(error);
  process.exitCode = 1;
}
