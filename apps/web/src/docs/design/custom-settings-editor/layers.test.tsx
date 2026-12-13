import { expect, test, vi } from 'vite-plus/test';
import { mountLayers } from './layers';

test('inserting slots and layers preserves active recipes and their dial assignments', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const root = host.attachShadow({ mode: 'open' });
  const click = (selector: string) => root.querySelector<HTMLButtonElement>(selector)!.click();
  const create = (selector: string) => {
    click(selector);
    root.querySelector<HTMLSelectElement>('select')!.value = '0';
    click('.slotform .primary');
  };
  const original = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollIntoView');
  const scroll = vi.spyOn(window, 'scrollTo').mockImplementation(() => {});
  Element.prototype.scrollIntoView = vi.fn();
  try {
    mountLayers(root);
    const dialog = root.querySelector('dialog')!;
    dialog.showModal = () => {
      dialog.open = true;
    };
    dialog.close = () => {
      dialog.open = false;
    };
    click('[data-order]');
    create('[data-insert="11"]');
    expect(root.querySelector('#slots-1 .entry:nth-child(2)')?.textContent).toContain('Soft fade');
    create('[data-newlayer="1"]');
    expect(root.querySelector('#slots-1 .code')?.textContent).toBe('C11');
    click('[data-close]');
    expect(root.querySelector('[data-swipe="2"]')?.textContent).toContain('Golden hour');
    click('[data-tab="3"]');
    expect(root.querySelector('[data-map="2"]')?.textContent).toContain('C23');
  } finally {
    scroll.mockRestore();
    if (original) Object.defineProperty(Element.prototype, 'scrollIntoView', original);
    else Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
    host.remove();
  }
});

import { createInitialState, cloneFilm } from '../../../features/playback/editor/model';
import type { EditorLayers } from '../../../features/playback/editor/unified-editor';

function editor() {
  const host = document.createElement('div');
  const root = host.attachShadow({ mode: 'open' });
  let state = createInitialState();
  let layers!: EditorLayers;
  const controller = mountLayers(root, {
    read: () => state,
    publish: (next, view) => {
      state = next;
      layers = view;
    },
  });
  return {
    root,
    get state() {
      return state;
    },
    get layers() {
      return layers;
    },
    change: (id: string, value: number) =>
      controller.update(state, { ...state, recipe: { ...state.recipe, [id]: value } }),
    update: controller.update,
    click: (selector: string) => root.querySelector<HTMLButtonElement>(selector)!.click(),
  };
}

test('a dial changes the editor and a camera edit belongs to the winning slot', () => {
  const e = editor();
  expect(e.layers.rows.color.map((m) => m.code)).toEqual(['C1', 'C11', 'C21']);
  e.change('color', 0);
  expect(e.layers.active.filter((m) => m.dirty).map((m) => m.code)).toEqual(['C21']);
  e.click('[data-tab="3"]');
  e.click('[data-use="4"]');
  expect(e.state.recipe.color).toBe(3);
  e.click('[data-use="5"]');
  expect(e.state.recipe.color).toBe(0);
  e.layers.action('save');
  expect(e.state.savedRecipe.color).toBe(0);
  expect(e.layers.active[2].dirty).toBe(false);
});

test('solo can edit an overridden setting and reset it without changing other slots', () => {
  const e = editor();
  e.click('[data-solo="1"]');
  expect(e.state.slot).toBe('C11');
  e.change('color', 0);
  e.click('[data-solo="1"]');
  expect(e.state.recipe.color).toBe(4);
  e.click('[data-solo="1"]');
  expect(e.state.recipe.color).toBe(0);
  e.layers.action('reset');
  expect(e.state.recipe.color).toBe(3);
});

test('inline film edits stay with a recipe across slot changes', () => {
  const e = editor();
  const original = e.state.film.knots[0];
  const film = cloneFilm(e.state.film);
  film.knots[0] += 0.02;
  e.update(e.state, { ...e.state, film });
  e.layers.action('save');
  e.click('[data-next="0"]');
  expect(e.state.filmId).toBe('provia');
  e.click('[data-prev="0"]');
  expect(e.state.filmId).toBe('classic-chrome');
  expect(e.state.film.knots[0]).toBeCloseTo(original + 0.02);
});
