import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { LayerCamera } from './layer-camera';
import { expect, test } from 'vite-plus/test';
import { createInitialState, NEUTRAL_RECIPE } from '../../../features/playback/editor/model';
import { develop } from '../../../features/playback/editor/picture';
import { createLayers } from './layers';

test('a color edit belongs to the winner and comparison removes only that layer', () => {
  const initial = createInitialState(),
    stack = createLayers(initial);
  const s = stack.project(initial);
  expect(stack.compose().rows.color.map((m) => m.code)).toEqual(['C1', 'C11', 'C21']);
  stack.update(s, { ...s, recipe: { ...s.recipe, color: 2 } });
  expect(stack.active(2).draft.get(4)).toBe(2);
  stack.select(2);
  expect(stack.compose('without').recipe.color).toBe(3);
  expect(stack.compose('saved').recipe.color).toBe(4);
  expect(stack.compose().recipe.color).toBe(2);
  stack.include(stack.active(2), 4, true);
  expect(stack.active(2).draft.size).toBe(0);
  stack.include(stack.active(2), 4, false);
  expect(stack.compose().recipe.color).toBe(3);
});
test('solo edits the lower recipe while flattening keeps all winners', () => {
  const initial = createInitialState(),
    stack = createLayers(initial);
  stack.select(0, true);
  const s = stack.project(initial);
  const next = stack.update(s, {
    ...s,
    recipeAutoUpdate: true,
    recipe: { ...s.recipe, color: 2 },
    film: { ...s.film },
  });
  expect(next.recipe.color).toBe(2);
  expect(stack.active(0).draft.size).toBe(0);
  expect(stack.copy('All').values[4]).toBe(4);
  stack.select(0);
  expect(stack.compose().recipe.color).toBe(4);
  stack.active(2).protected = true;
  stack.change(stack.active(2), 4, 0);
  expect(stack.compose().recipe.color).toBe(4);
});
test('assignments follow moved slots, even with duplicate recipes, and cancel restores groups', () => {
  const stack = createLayers(createInitialState()),
    undo = stack.checkpoint();
  const golden = stack.active(1);
  stack.insert(1, 0, golden);
  stack.moveSlot(1, 1, 2, 2);
  stack.moveLayer(2, 1);
  stack.use(1);
  expect(stack.active(1)).toBe(golden);
  expect(stack.code(1)).toBe('C13');
  stack.remove(1, 2);
  expect(stack.assigned(1)).toBe(-1);
  undo();
  expect(stack.code(1)).toBe('C11');
  expect(stack.assigned(1)).toBe(1);
  expect(stack.active(1)).toBe(stack.library.find((r) => r.name === 'Golden hour'));
});
test('a new layer starts at C11 and can be switched off independently', () => {
  const stack = createLayers(createInitialState(), true);
  stack.insert(1, 0, stack.library[0], true);
  expect(stack.code(1)).toBe('C11');
  stack.step(1, 1);
  expect(stack.code(1)).toBe('OFF');
  expect(stack.code(0)).toBe('C1');
});
test('range, priority and detail affect the picture and film-only bypasses them', () => {
  const pixels = Uint8ClampedArray.from({ length: 7 * 7 * 4 }, (_, i) =>
    i % 4 === 3 ? 255 : 60 + ((i * 53) % 190),
  );
  const src = { w: 7, h: 7, pixels, histogram: [] };
  const { film } = createInitialState();
  function render(changes: Record<string, number>, only = false) {
    const out = { data: new Uint8ClampedArray(pixels.length) } as ImageData;
    develop(film, { ...NEUTRAL_RECIPE, ...changes }, only, src, out);
    return out.data;
  }
  const changes: Record<string, number>[] = [
    { dr: 3 },
    { priority: 2 },
    { sharp: 4 },
    { clarity: 9 },
    { nr: 2 },
    { nr: 8 },
  ];
  for (const setting of changes) {
    expect(render(setting)).not.toEqual(render({}));
    expect(render(setting, true)).toEqual(render({}, true));
  }
});

test('a Library preview and a saved film edit leave unrelated slots intact', () => {
  const initial = createInitialState(),
    stack = createLayers(initial);
  const s = stack.project(initial);
  const preview = stack.preview(s, stack.library[0]);
  expect(preview.recipe.color).toBe(1);
  expect(stack.compose().recipe.color).toBe(4);
  const film = { ...s.film, base: 1 };
  stack.update(s, { ...s, film });
  stack.saveSetting(stack.active(0), 0);
  expect(stack.compose('saved').film).toEqual(film);
  stack.removeLayer(1);
  expect(stack.assigned(1)).toBe(-1);
  expect(stack.code(1)).toBe('C11');
});

test('the camera pad follows the drawn sidebar, remembers the selected slot and returns to its row', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <LayerCamera />, host);
  const pressKeys = (...keys: string[]) => {
    for (const key of keys) {
      const button = host.querySelector<HTMLButtonElement>('button[aria-label="' + key + '"]')!;
      button.click();
      flush();
    }
  };
  const focused = () =>
    host.querySelector('.layer-panel [data-focus]')?.textContent ??
    host.querySelector('.layer-line[data-focused]')?.textContent;
  try {
    await new Promise<void>((done) => queueMicrotask(done));
    pressKeys('BACK', '▲', 'OK');
    expect(focused()).toContain('C1 Chrome');
    pressKeys('▼', '▶');
    expect(focused()).toContain('C12 Overcast');
    pressKeys('OK');
    expect(focused()).toContain('C12 Overcast');
    pressKeys('▼', 'BACK');
    expect(focused()).toContain('C12 Overcast');
    pressKeys('OK', '▼', 'OK');
    expect(focused()).toContain('C13 Neon');
    pressKeys('▼', '▼');
    expect(focused()).toContain('EDIT LAYERS');
    pressKeys('OK', '▼', 'OK', 'OK');
    expect(focused()).toContain('C1');
    pressKeys('▼', 'OK', 'Fn');
    expect(host.querySelector('[data-anchor=layer-0]')?.textContent).toContain('C2 Chrome');
    pressKeys('▼', 'OK', 'BACK');
    expect(focused()).toContain('LIBRARY');
    pressKeys('▼', 'OK', 'BACK');
    expect(focused()).toContain('CONTROLS');
    pressKeys('Q', '▼', '▼', '▼', 'OK');
    expect(focused()).toContain('C2 Chrome');
  } finally {
    dispose();
    host.remove();
  }
});

test('browsing slots previews only that layer and leaves the saved selection unchanged', () => {
  const stack = createLayers(createInitialState());
  const trial = stack.compose('live', { layer: 1, slot: 1 });
  expect(trial.recipe.wb).toBe(stack.layers[1].slots[1].values[1]);
  expect(trial.recipe.shadow).toBe(stack.active(2).values[3]);
  expect(stack.code(1)).toBe('C11');
  expect(stack.compose().recipe.wb).not.toBe(trial.recipe.wb);
  expect(stack.compose('live', { layer: 2, slot: -1 }).recipe.color).toBe(
    stack.active(1).values[4],
  );
});
