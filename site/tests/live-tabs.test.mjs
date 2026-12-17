import assert from 'node:assert/strict';
import test from 'node:test';
import { preload, select } from '../src/scripts/live-tabs.mjs';

function fixture() {
  const buttons = Array.from({ length: 4 }, (_, i) => ({
    'aria-pressed': String(i === 0),
    setAttribute(name, value) { this[name] = value; },
  }));
  const panels = buttons.map((_, i) => ({
    hidden: i !== 0,
    source: i ? { dataset: { srcset: 'narrow' + i } } : { dataset: {}, srcset: 'narrow0' },
    img: i ? { dataset: { src: 'wide' + i } } : { dataset: {}, src: 'wide0' },
    querySelector(name) { return this[name]; },
  }));
  return { buttons, panels };
}

test('pressing_one_shows_only_its_picture', () => {
  const { buttons, panels } = fixture();
  select(buttons, panels, 2);
  assert.deepEqual(panels.map(p => p.hidden), [true, true, false, true]);
});

test('exactly_one_button_is_pressed', () => {
  const { buttons, panels } = fixture();
  select(buttons, panels, 1);
  select(buttons, panels, 3);
  assert.deepEqual(buttons.map(b => b['aria-pressed']), ['false', 'false', 'false', 'true']);
});

function loaded(panel, i) {
  assert.equal(panel.source.srcset, 'narrow' + i);
  assert.equal(panel.img.src, 'wide' + i);
  assert.deepEqual(panel.source.dataset, {});
  assert.deepEqual(panel.img.dataset, {});
}

test('a_press_before_preload_still_shows_the_picture', () => {
  const { buttons, panels } = fixture();
  select(buttons, panels, 1);
  loaded(panels[1], 1);
  assert.equal(panels[1].hidden, false);
});

test('preload_fills_every_hidden_picture', () => {
  const { panels } = fixture();
  preload(panels);
  panels.forEach(loaded);
  assert.deepEqual(panels.map(p => p.hidden), [false, true, true, true]);
});
