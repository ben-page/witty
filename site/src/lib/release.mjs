// @ts-check
import { REPO_URL } from '../../site.config.mjs';

/**
 * @typedef {{version: string, label: string, tag: string, archive: string,
 *   size: number, sha256: string, placeholder?: true}} Release
 */

/** @param {unknown} value @returns {Release} */
export function validateRelease(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    throw new Error('Expected a release object');
  }
  const release = /** @type {Release} */ (value);
  const text = /** @type {const} */ (['version', 'label', 'tag', 'archive']);
  const allowed = [...text, 'size', 'sha256', 'placeholder'];
  for (const field of Object.keys(release)) {
    if (!allowed.includes(field)) throw new Error(`Unknown release field: ${field}`);
  }
  for (const field of text) {
    if (typeof release[field] !== 'string' || !release[field].trim()) {
      throw new Error(`Expected a non-empty ${field}`);
    }
  }
  if (release.tag !== `v${release.version}`) throw new Error('Expected tag v<version>');
  if (release.archive !== `witty-${release.version}-x86_64-linux.tar.xz`) {
    throw new Error('Wrong archive for release version');
  }
  if (!Number.isInteger(release.size) || release.size <= 0) throw new Error('Invalid size');
  if (typeof release.sha256 !== 'string' || !/^[0-9a-f]{64}$/.test(release.sha256)) {
    throw new Error('Invalid sha256');
  }
  if ('placeholder' in release && release.placeholder !== true) throw new Error('Invalid placeholder');
  return release;
}

/** @param {Release} release */
export function isPlaceholder(release) {
  return release.placeholder === true;
}

/** @param {Release} release */
export function downloadUrl({ tag, archive }) {
  return `${REPO_URL}/releases/download/${encodeURIComponent(tag)}/${encodeURIComponent(archive)}`;
}

/** @param {Release} release */
export function sumUrl(release) {
  return downloadUrl(release) + '.sha256';
}

/** @param {Release} release */
export function folderName({ archive }) {
  return archive.slice(0, -'.tar.xz'.length);
}

/** @param {Release} release */
export function sizeLabel({ size }) {
  return (size / 1_000_000).toFixed(1) + ' MB';
}
