// @ts-check

/** @param {HTMLPictureElement} panel */
function load(panel) {
  const source = panel.querySelector('source');
  const img = panel.querySelector('img');
  if (source?.dataset.srcset) {
    source.srcset = source.dataset.srcset;
    delete source.dataset.srcset;
  }
  if (img?.dataset.src) {
    img.src = img.dataset.src;
    delete img.dataset.src;
  }
}

/**
 * @param {HTMLButtonElement[]} buttons
 * @param {HTMLPictureElement[]} panels
 * @param {number} i
 */
export function select(buttons, panels, i) {
  load(panels[i]);
  buttons.forEach((button, j) => {
    button.setAttribute('aria-pressed', String(i === j));
    panels[j].hidden = i !== j;
  });
}

/** @param {HTMLPictureElement[]} panels */
export function preload(panels) {
  panels.forEach(load);
}

/** @param {ParentNode} root */
export function wire(root) {
  const buttons = Array.from(root.querySelectorAll('button'));
  const panels = Array.from(root.querySelectorAll('picture'));
  buttons.forEach((button, i) => button.addEventListener('click', () => select(buttons, panels, i)));
  if (document.readyState === 'complete') preload(panels);
  else window.addEventListener('load', () => preload(panels), { once: true });
}
