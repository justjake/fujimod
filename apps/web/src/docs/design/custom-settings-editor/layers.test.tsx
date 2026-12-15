import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { ordered, nextPlace } from './organizer';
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
    host.querySelector('.organizer [data-current]')?.textContent ??
    host.querySelector('.layer-line[data-focused]')?.textContent;
  try {
    await new Promise<void>((done) => queueMicrotask(done));
    pressKeys('BACK', 'BACK', '▲', 'OK');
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
    pressKeys('OK', '▼', '▶');
    const beforeMove = Array.from(
      host.querySelectorAll<HTMLElement>('.org-list [data-entry]'),
      (el) => el.dataset.entry,
    );
    pressKeys('OK');
    expect(
      Array.from(
        host.querySelectorAll<HTMLElement>('.org-list [data-entry]'),
        (el) => el.dataset.entry,
      ),
    ).toEqual(beforeMove);
    expect(host.querySelectorAll('.org-list [data-kind=append] button:disabled')).toHaveLength(3);
    expect(host.querySelectorAll('.org-list [data-kind=between] button:disabled')).toHaveLength(3);
    expect(host.querySelector('.organizer [data-moving]')).toBeTruthy();
    expect(host.querySelectorAll('.org-list [data-kind=slot]')).toHaveLength(13);
    pressKeys(...Array<string>(7).fill('▼'));
    expect(focused()).toContain('C11');
    expect(focused()).toContain('Chrome');
    pressKeys('BACK');
    expect(focused()).toContain('C1');
    pressKeys('▶', 'OK');
    expect(focused()).toContain('C1');
    pressKeys('▼', 'OK', 'Fn');
    expect(host.querySelector('[data-anchor=layer-0]')?.textContent).toContain('C2 Chrome');
    pressKeys('▼', 'OK', 'BACK');
    expect(focused()).toContain('LIBRARY');
    pressKeys('▼', 'OK', 'BACK');
    expect(focused()).toContain('CONTROLS');
    pressKeys('Q', '▼', '▼', '▼');
    expect(host.querySelectorAll('.shooting-rows > div')).toHaveLength(16);
    pressKeys('LAYERS');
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

test('the preview preserves assignments while passing through groups, including when moving a layer', () => {
  const stack = createLayers(createInitialState());
  const from = { l: 0, j: 6 };
  const to = nextPlace(stack, { from, to: from }, 1);
  expect(to).toEqual({ l: 1, j: 0 });
  const projection = ordered(stack, { from, to });
  expect(projection[1].slots[0].recipe.name).toBe('Portrait');
  expect(projection[1].slots[1].active).toBe(true);
  expect(stack.active(1).name).toBe('Golden hour');
  expect(stack.layers[0].slots.length).toBe(7);
  expect(nextPlace(stack, { from, to }, -1)).toEqual(from);
  const moving = { from: { l: 1 }, to: { l: 1 } };
  expect(nextPlace(stack, moving, -1)).toEqual({ l: 1 });
  expect(ordered(stack, { ...moving, to: { l: 2 } }).map((a) => a.name)).toEqual([
    'BASE',
    'FINISH',
    'LIGHT',
  ]);
  expect(stack.assigned(1)).toBe(1);
});

test('a single Library recipe is the only target and playback starts from independent as-shot values', () => {
  const shot = createInitialState({ mode: 'raw', recipe: { ...NEUTRAL_RECIPE, color: 0 } });
  const camera = createLayers(shot);
  const single = createLayers(shot, true, {
    kind: 'recipe',
    recipe: camera.library[0],
    code: 'LIBRARY',
  });
  const s = single.project(shot);
  expect(s.layerRows?.map((r) => r.item)).toContain('move');
  expect(single.compose().rows.color.map((m) => m.code)).toEqual(['LIBRARY']);
  single.update(s, { ...s, recipe: { ...s.recipe, color: 2 } });
  expect(camera.library[0].draft.get(4)).toBe(2);
  expect(camera.compose().recipe.color).toBe(4);
  const raw = createLayers(shot, true, {
    kind: 'raw',
    layers: camera.layers,
    library: camera.library,
  });
  expect(raw.layers.every((a) => a.active === -1)).toBe(true);
  expect(raw.project(shot).recipe).toEqual(shot.recipe);
  raw.activate(2, 0);
  const applied = raw.project(shot);
  expect(applied.recipe.color).toBe(4);
  raw.update(applied, { ...applied, recipe: { ...applied.recipe, color: 3 } });
  expect(raw.compose().recipe.color).toBe(3);
  expect(camera.active(2).draft.size).toBe(0);
  raw.applyPreset(raw.library[0]);
  expect(raw.compose().recipe.color).toBe(2);
  expect(raw.layers[0].slots).toHaveLength(7);
  expect(shot.recipe.color).toBe(0);
});

test('shooting, individual recipes and playback enter the same editor with distinct scopes', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <LayerCamera />, host);
  const pressKeys = (...keys: string[]) => {
    for (const k of keys) {
      host.querySelector<HTMLButtonElement>('button[aria-label="' + k + '"]')!.click();
      flush();
    }
  };
  try {
    await new Promise<void>((done) => queueMicrotask(done));
    pressKeys('OK');
    expect(host.querySelector('[data-anchor="setting-color"][data-focused]')).toBeTruthy();
    pressKeys('MENU', '▼', '▼', '▼', '▼', '▼', 'OK');
    expect(host.querySelector('.organizer .k-title')?.textContent).toContain(
      'EDIT/SAVE CUSTOM SETTING',
    );
    pressKeys('OK');
    expect(host.querySelector('[data-anchor="layer-move"]')?.textContent).toContain(
      'ADD TO FAVORITES',
    );
    expect(host.querySelector('[data-anchor="layer-0"]')).toBeNull();
    pressKeys('▼', 'OK');
    expect(host.querySelectorAll('[data-kind="append"]')).toHaveLength(3);
    pressKeys('BACK', 'MENU', 'PLAY ▶', 'OK');
    expect(host.querySelector('[data-anchor="layer-reset"]')?.textContent).toContain('AS SHOT');
    expect(host.querySelectorAll('.layer-name strong')).toHaveLength(3);
    expect(
      Array.from(host.querySelectorAll('.layer-name strong')).every(
        (e) => e.textContent?.trim() === 'OFF',
      ),
    ).toBe(true);
    pressKeys('▼', '▶');
    expect(host.querySelector('[data-anchor="layer-0"]')?.textContent).toContain('C1 Chrome');
  } finally {
    dispose();
    host.remove();
  }
});

test('shooting and Q show live ownership, pending edits, saves, solo and OFF on the camera pad', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <LayerCamera />, host);
  const keys = (...sequence: string[]) => {
    for (const key of sequence) {
      host.querySelector<HTMLButtonElement>('button[aria-label="' + key + '"]')!.click();
      flush();
    }
  };
  const color = () => host.querySelector<HTMLElement>('.shooting-line[data-setting=color]')!;
  const dots = () => host.querySelectorAll('.shooting-panel .k-edited').length;
  try {
    await new Promise<void>((done) => queueMicrotask(done));
    expect(
      Array.from(host.querySelectorAll('.active-layer'), (e) => e.getAttribute('data-slot')),
    ).toEqual(['C1', 'C11', 'C21']);
    expect(color().querySelectorAll('.owner-edges i')).toHaveLength(3);
    expect(color().dataset.winner).toBe('C21');
    keys('◀');
    expect(dots()).toBe(2);
    expect(color().querySelector('[data-winning]')?.textContent).toBe('C21');
    keys('Fn');
    expect(host.querySelector('.layer-panel')?.textContent).toContain('SAVE TO C11');
    keys('OK');
    expect(dots()).toBe(0);
    keys('◀', 'Fn', '▼', 'OK');
    expect(dots()).toBe(0);
    expect(color().textContent).toContain('+1');
    const tile = () => host.querySelector<HTMLElement>('.active-layer[data-focus]')?.dataset.slot;
    keys('▲', '▶', '▲');
    expect(tile()).toBe('C21');
    keys('◀', '◀', '◀');
    expect(tile()).toBe('C1');
    keys('▶', '▼');
    expect(color().hasAttribute('data-focus')).toBe(true);
    keys('▲');
    expect(tile()).toBe('C11');
    expect(color().dataset.winner).toBe('C21');
    keys('▶', 'OK', '▲', 'OK');
    expect(tile()).toBe('OFF');
    expect(color().dataset.winner).toBe('C11');
    keys('DIAL +', '◀', 'Fn');
    expect(color().querySelectorAll('.contributor')).toHaveLength(1);
    expect(color().dataset.winner).toBe('C11');
    keys('Fn', 'Q', '▲', '◀', '▶', '▶', '▶', '▶');
    expect(host.querySelector('.shooting-line[data-focus]')?.getAttribute('data-setting')).toBe(
      'film',
    );
    keys('◀', '◀', '◀');
    expect(color().dataset.winner).toBe('C21');
    keys('Fn', 'OK', 'BACK');
    expect(host.querySelectorAll('.active-layer')).toHaveLength(2);
    expect(color().querySelectorAll('.contributor')).toHaveLength(3);
    keys('BACK');
    expect(host.querySelectorAll('.active-layer')).toHaveLength(3);
  } finally {
    dispose();
    host.remove();
  }
});
test('saving to a lower layer copies the visible value without clearing the winning draft', () => {
  const camera = createLayers(createInitialState());
  camera.setValue(4, 2);
  camera.saveSetting(camera.active(0), 4);
  expect(camera.active(0).values[4]).toBe(2);
  expect(camera.active(2).draft.get(4)).toBe(2);
  camera.setAuto(true);
  expect(camera.active(2).draft.size).toBe(0);
  camera.setValue(4, 1);
  expect(camera.active(2).values[4]).toBe(1);
  expect(camera.contributors(4).some((m) => m.dirty)).toBe(false);
});
