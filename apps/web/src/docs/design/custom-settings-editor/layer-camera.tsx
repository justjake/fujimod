import { For, Show, createMemo, createSignal, onSettled, untrack } from 'solid-js';
import { MenuView, followFocus } from '../../../design/kit/menu';
import { TitleBar, LegendBar, Badge, EditedDot } from '../../../design/kit/pieces';
import type { Action, Menu } from '../../../design/kit/terms';
import { ThemedScreen } from '../../../design/kit/theme';
import { designLook } from '../../../design/looks';
import { SWATCHES, DEFAULT_ACCENTS } from '../../../design/themes';
import { Fit, CameraKeys, PROTOTYPE_KEYS, type CameraKey } from '../../../design/screen';
import {
  createInitialState,
  enterSection,
  press,
  typing,
  type UnifiedState,
  type RecipeItem,
} from '../../../features/playback/editor/model';
import { Keyboard } from '../../../features/playback/editor/overlays';
import { UnifiedEditor, type EditorLayers } from '../../../features/playback/editor/unified-editor';
import { createLayers } from './layers';
import { ids, type LayerRecipe } from './layer-settings';
import './layers.css';

type Row = Action & {
  candidate?: { layer: number; slot: number };
  section?: string;
  turn?: (by: number) => void;
  place?: { l: number; j?: number };
};
type Page = {
  preview?: LayerRecipe;
  title: string;
  rows: () => Row[];
  full?: boolean;
  cancel?: () => void;
  done?: () => void;
  quick?: boolean;
};
type Input = CameraKey | 'layers' | 'compare' | 'fn1';
const row = (label: string, run: () => void, detail?: string, extra?: Partial<Row>): Row => ({
  term: 'action',
  id: '',
  label,
  run,
  detail,
  ...extra,
});

export type LayerExample = 'quick' | 'edited' | 'layers' | 'compare' | 'controls' | 'edit';
export function LayerCamera(props: { example?: LayerExample }) {
  const initial = createInitialState();
  let stack = createLayers(initial);
  const [without, setWithout] = createSignal(false);
  const [state, setState] = createSignal(enterSection(stack.project(initial), 'recipe'));
  const [page, setPage] = createSignal<Page>();
  // A single key can dismiss more than one level. Keep its return position
  // together with the menu so a new focus never measures the outgoing list.
  const history: { page: Page; focus: number; scroll: number }[] = [];
  let tapped: number | undefined;
  const [focus, setFocus] = createSignal(0);
  const [scroll, setScroll] = createSignal(0);
  const [naming, setNaming] = createSignal<UnifiedState>();
  let named: (value: string) => void;
  let layerName = false;
  let root!: HTMLDivElement;
  const refresh = () => setState((s) => stack.project(s));
  function items(p: Page) {
    return p.rows().map((r, i) => ({ ...r, id: String(i) }));
  }
  const rows = createMemo(() => {
    state();
    const p = page();
    return p ? items(p) : [];
  });
  function layout(p: Page, list: Row[]): Menu {
    const sections: Menu['sections'] = [];
    for (const r of list) {
      if (!sections.length || r.section) sections.push({ title: r.section, items: [] });
      sections.at(-1)!.items.push(r);
    }
    return { title: p.title, sections };
  }
  const menu = () => layout(page()!, rows());
  const room = () => (page()?.full ? 'full' : 'column');
  function point(i: number, p = page(), offset = scroll()) {
    if (!p) return;
    const list = items(p);
    const direction = i < focus() ? -1 : 1;
    let n = Math.max(0, Math.min(i, list.length - 1));
    while (list[n]?.disabled) n += direction;
    if (!list[n]) {
      n -= direction;
      while (list[n]?.disabled) n -= direction;
    }
    if (!list[n]) return;
    setFocus(n);
    if (p.quick) {
      requestAnimationFrame(() => {
        const tiles = root?.querySelector<HTMLElement>('.layer-tiles');
        const tile = tiles?.children[n] as HTMLElement | undefined;
        if (!tiles || !tile) return;
        const top = tile.offsetTop - tiles.offsetTop;
        tiles.scrollTop = Math.min(
          top,
          Math.max(tiles.scrollTop, top + tile.offsetHeight - tiles.clientHeight),
        );
      });
    } else setScroll(followFocus(layout(p, list), String(n), offset, p.full ? 'full' : 'column'));
  }
  function push(p: Page, start = 0) {
    const current = history.at(-1);
    if (current) {
      current.focus = tapped ?? focus();
      current.scroll = scroll();
    }
    history.push({ page: p, focus: start, scroll: 0 });
    setPage(p);
    point(start, p, 0);
  }
  function pop(cancel = false) {
    const old = history.pop();
    if (cancel) old?.page.cancel?.();
    const prev = history.at(-1);
    setPage(prev?.page);
    refresh();
    if (prev) point(prev.focus, prev.page, prev.scroll);
  }
  function close() {
    history.length = 0;
    setPage(undefined);
    refresh();
  }
  function rename(name: string, save: (v: string) => void, layer = false) {
    named = save;
    layerName = layer;
    setNaming({ ...state(), keyboard: typing(name, 'recipe-name'), recipeName: '' });
  }
  function type(s: UnifiedState) {
    if (s.keyboard) {
      setNaming(s);
      return;
    }
    setNaming(undefined);
    if (s.recipeName) named(s.recipeName);
    refresh();
  }
  function tint(l: number) {
    return () => <span class="layer-swatch" style={{ background: stack.color(l) }} />;
  }
  const slot = (l: number, j = stack.layers[l].active) =>
    stack.code(l, j) + ' ' + (stack.layers[l].slots[j]?.name ?? '');
  function overview() {
    close();
    setState((s) => ({
      ...enterSection(s, 'recipe'),
      scrollTo: 'recipe',
      compare: null,
      filmOnly: false,
    }));
  }
  function step(l: number, by: number) {
    stack.step(l, by);
    setState((s) =>
      stack.project({ ...s, focus: { kind: 'recipe', item: l }, scrollTo: undefined }),
    );
  }
  function fileAction(l: number, item: 'name' | 'author' | 'protect' | 'share') {
    stack.select(l);
    close();
    setState((s) => {
      const next = press({ ...s, focus: { kind: 'recipe', item } }, 'ok');
      return { ...next, focus: s.focus };
    });
  }
  function choose(l: number) {
    const a = stack.layers[l];
    push(
      {
        title: stack.name(l),
        rows: () => {
          const r = stack.active(l);
          return [
            ...[-1, ...a.slots.keys()].map((j) =>
              row(
                slot(l, j).trim(),
                () => {
                  stack.activate(l, j);
                  pop();
                },
                undefined,
                { checked: a.active === j, icon: tint(l), candidate: { layer: l, slot: j } },
              ),
            ),

            ...(r
              ? [
                  row('EDIT IMAGE', () => editImage(l, false), undefined, {
                    section: stack.code(l) + ' · ' + r.name,
                  }),
                  row(stack.solo() && stack.target() === l ? 'SHOW STACK' : 'SOLO', () =>
                    editImage(l, !(stack.solo() && stack.target() === l)),
                  ),
                  row('COMPARE WITHOUT ' + stack.code(l), () => {
                    editImage(l, false);
                    setWithout(true);
                    setState((s) => ({ ...s, compare: { b: 'opened', split: 0.5 } }));
                  }),
                  row('INCLUDED SETTINGS', () => membership(r), String(r.included.size)),
                  row('RECIPE OPTIONS', () =>
                    push({
                      title: slot(l),
                      rows: () => [
                        row('RENAME', () => fileAction(l, 'name'), r.name, {
                          disabled: r.protected,
                        }),
                        row('AUTHOR', () => fileAction(l, 'author'), r.author, {
                          disabled: r.protected,
                        }),
                        row('PROTECT', () => fileAction(l, 'protect'), r.protected ? 'ON' : 'OFF'),
                        row('SAVE AS NEW', () => copy(r)),
                        row('SHOW QR CODE', () => fileAction(l, 'share')),
                      ],
                    }),
                  ),

                  ...(r.draft.size
                    ? [
                        row('SAVE TO ' + stack.code(l), () => {
                          stack.commit(r);
                          refresh();
                        }),
                        row('RESET ' + stack.code(l), () => {
                          stack.reset(r);
                          refresh();
                        }),
                      ]
                    : []),
                ]
              : []),
            row(
              'Q TILE',
              () => {
                a.tile = !a.tile;
                refresh();
              },
              a.tile ? 'ON' : 'OFF',
              { section: 'LAYER' },
            ),
            row('RENAME LAYER', () =>
              rename(
                stack.name(l),
                (v) => {
                  a.name = v;
                  pop();
                },
                true,
              ),
            ),
          ];
        },
      },
      a.active + 1,
    );
  }
  function editImage(l: number, solo: boolean) {
    stack.select(l, solo);
    setWithout(false);
    close();
    const r = stack.active(l);
    const eligible = (id: string, i: number) =>
      i > 0 && r.included.has(i) && id in state().recipe && !id.startsWith('shift');
    const first =
      ids.find((id, i) => eligible(id, i) && stack.owners(i).at(-1) === l) ?? ids.find(eligible);
    setState((s) => ({
      ...s,
      filmOnly: false,
      compare: null,
      collapsed: {
        ...s.collapsed,
        recipe: true,
        film: !!first,
        light: false,
        color: false,
        detail: false,
        effects: false,
      },
      focus: first ? { kind: 'setting', id: first } : { kind: 'film-curve' },
      scrollTo: first ? undefined : 'film',
    }));
  }
  function inspect(id: string) {
    const i = ids.indexOf(id);
    if (i < 0) return;
    push({
      title: stack.labels[i] + '  ' + stack.value(i),
      rows: () =>
        stack.layers.flatMap((_, l) => {
          const r = stack.active(l);
          if (!r) return [];
          const included = r.included.has(i),
            code = stack.code(l);
          const extra = { icon: tint(l), disabled: r.protected };
          return [
            ...(included && !state().recipeAutoUpdate
              ? [
                  row(
                    'SAVE TO ' + code,
                    () => {
                      stack.saveSetting(r, i);
                      pop();
                    },
                    stack.value(i, l),
                    extra,
                  ),
                ]
              : []),
            row(
              (included ? 'REMOVE FROM ' : 'INCLUDE IN ') + code,
              () => {
                stack.include(r, i, !included);
                pop();
              },
              included ? stack.value(i, l) : undefined,
              extra,
            ),
            ...(included
              ? [row('SOLO ' + code, () => editImage(l, true), r.name, { icon: tint(l) })]
              : []),
          ];
        }),
    });
  }
  function membership(r: LayerRecipe) {
    push({
      preview: r,
      title: r.name,
      rows: () =>
        stack.labels.map((label, i) => {
          const v = r.draft.get(i) ?? r.values[i];
          const change = (by: number) => {
            const n = stack.options[i].length;
            stack.change(r, i, (v + by + n) % n);
          };
          return row(
            label,
            () => {
              if (!r.included.has(i)) {
                stack.include(r, i, true);
                refresh();
                return;
              }
              push({
                preview: r,
                title: label,
                rows: () => [
                  row(
                    'REMOVE FROM RECIPE',
                    () => {
                      stack.include(r, i, false);
                      pop();
                    },
                    undefined,
                    { follows: 'destroys' },
                  ),
                  ...stack.options[i].map((option, j) =>
                    row(
                      option,
                      () => {
                        stack.change(r, i, j);
                        pop();
                      },
                      undefined,
                      { checked: j === v },
                    ),
                  ),
                ],
              });
            },
            r.included.has(i) ? stack.options[i][v] + (r.draft.has(i) ? ' •' : '') : '—',
            { turn: change, disabled: r.protected, checked: r.included.has(i) },
          );
        }),
    });
  }
  function copy(r?: LayerRecipe) {
    rename(r ? r.name + ' 2' : 'Combined', (name) => {
      const created = stack.copy(name, r);
      detail(created);
    });
  }
  function detail(r: LayerRecipe) {
    push({
      title: r.name,
      preview: r,
      rows: () => [
        row('ADD TO FAVORITES', () => places(r)),
        row('EDIT SETTINGS', () => membership(r), String(r.included.size)),
        ...(r.draft.size
          ? [
              row('SAVE CHANGES', () => {
                stack.commit(r);
                refresh();
              }),
              row('RESET CHANGES', () => {
                stack.reset(r);
                refresh();
              }),
            ]
          : []),
        row(
          'RENAME',
          () =>
            rename(r.name, (v) => {
              r.name = v;
              pop();
            }),
          undefined,
          { disabled: r.protected },
        ),
        row('SAVE AS NEW', () => copy(r)),
      ],
    });
  }
  function library(pick?: (r: LayerRecipe) => void) {
    push({
      title: 'LIBRARY',
      rows: () => [
        ...(pick
          ? [row('NEW RECIPE', () => rename('', (name) => pick(stack.recipe(name, {}))))]
          : []),
        ...stack.library.map((r) =>
          row(r.name, () => (pick ? pick(r) : detail(r)), r.included.size + ' SETTINGS'),
        ),
      ],
    });
  }
  function places(r: LayerRecipe) {
    push({ title: 'ADD TO FAVORITES', full: true, rows: () => arrangement(r) });
  }
  function arrangement(recipe?: LayerRecipe) {
    function add(l: number, j: number, newLayer = false) {
      const save = (r: LayerRecipe) => {
        stack.insert(l, j, r, newLayer);
        if (recipe) {
          stack.activate(l, j);
          close();
        } else pop();
      };
      if (recipe) save(recipe);
      else library(save);
    }
    return stack.layers.flatMap((a, l) => {
      const rows: Row[] = [];
      const grip = () => (
        <span class="layer-grip" style={{ color: stack.color(l) }}>
          ☰
        </span>
      );
      rows.push(
        row(
          stack.name(l),
          () =>
            push({
              title: stack.name(l),
              rows: () => [
                row('RENAME LAYER', () =>
                  rename(
                    stack.name(l),
                    (v) => {
                      a.name = v;
                      pop();
                    },
                    true,
                  ),
                ),
                ...(l
                  ? [
                      row('MOVE LAYER', () => moveTo(l), undefined, {
                        disabled: stack.layers.length < 3,
                      }),
                      row(
                        'REMOVE LAYER',
                        () => {
                          stack.removeLayer(l);
                          pop();
                        },
                        undefined,
                        { follows: 'destroys' },
                      ),
                    ]
                  : []),
              ],
            }),
          recipe ? '' : l ? 'LAYER ' + (l + 1) : 'LAYER 1',
          { icon: l && !recipe ? grip : tint(l), place: { l }, disabled: !!recipe },
        ),
      );
      for (let j = 0; j <= a.slots.length; j++) {
        if (a.slots.length < 10 && (recipe || j === a.slots.length))
          rows.push(
            row('+ CREATE ' + stack.code(l, j), () => add(l, j), stack.name(l), {
              place: { l, j },
            }),
          );
        const r = a.slots[j];
        if (!r) continue;
        rows.push(
          row(
            slot(l, j),
            () => {
              if (recipe) {
                a.slots[j] = recipe;
                stack.activate(l, j);
                close();
                return;
              }
              push({
                title: stack.code(l, j),
                rows: () => [
                  row('MOVE ' + stack.code(l, j), () => moveTo(l, j)),
                  row('EDIT SETTINGS', () => membership(r)),
                  ...(a.slots.length < 10
                    ? [
                        row('INSERT ABOVE', () => {
                          pop();
                          add(l, j);
                        }),
                        row('INSERT BELOW', () => {
                          pop();
                          add(l, j + 1);
                        }),
                      ]
                    : []),
                  row('REPLACE', () =>
                    library((next) => {
                      a.slots[j] = next;
                      if (!stack.library.includes(next)) stack.library.push(next);
                      pop();
                      pop();
                    }),
                  ),
                  row(
                    'REMOVE ' + stack.code(l, j),
                    () => {
                      stack.remove(l, j);
                      pop();
                    },
                    r.name,
                    { follows: 'destroys' },
                  ),
                ],
              });
            },
            recipe ? 'REPLACE' : a.active === j ? 'ACTIVE' : '',
            { icon: recipe ? tint(l) : grip, place: { l, j } },
          ),
        );
      }
      rows.push(row('+ CREATE LAYER', () => add(l + 1, 0, true), 'C' + (10 * (l + 1) + 1)));
      return rows;
    });
  }
  function moveTo(l: number, j?: number) {
    const title = j === undefined ? stack.name(l) : slot(l, j);
    const destinations = stack.layers.flatMap((a, to) => {
      if (j === undefined)
        return to === 0
          ? []
          : [
              row(
                stack.name(to),
                () => {
                  stack.moveLayer(l, to);
                  finish(to);
                },
                'LAYER ' + (to + 1),
                { checked: l === to, icon: tint(to) },
              ),
            ];
      const size = a.slots.length;
      const count = size + Number(l !== to && size < 10);
      return Array.from({ length: count }, (_, at) =>
        row(
          stack.code(to, at),
          () => {
            stack.moveSlot(l, j, to, at);
            finish(to, at);
          },
          at === size ? 'END' : (to !== l && size === 10 ? 'SWAP · ' : '') + a.slots[at].name,
          {
            section: at === 0 ? stack.name(to) : undefined,
            checked: to === l && at === j,
            icon: tint(to),
          },
        ),
      );
    });
    function finish(l: number, j?: number) {
      pop();
      pop();
      const parent = history.at(-1);
      if (parent)
        point(
          parent.page.rows().findIndex((r) => r.place?.l === l && r.place.j === j),
          parent.page,
        );
    }
    push(
      { title: 'MOVE ' + title, full: true, rows: () => destinations },
      destinations.findIndex((r) => r.checked),
    );
  }
  function edit() {
    const rollback = stack.checkpoint();
    push({
      title: 'EDIT LAYERS',
      full: true,
      rows: () => [...arrangement(), row('DONE', () => pop())],
      cancel: rollback,
      done: () => pop(),
    });
  }
  function binding(n: number) {
    push({
      title: stack.controlName(n),
      rows: () =>
        stack.layers.map((a, l) =>
          row(
            stack.name(l),
            () => {
              push({
                title: 'PICK ACTION',
                rows: () =>
                  [-2, -1, ...a.slots.keys()].map((j) =>
                    row(
                      j === -2 ? 'CYCLE ' + stack.name(l) : slot(l, j),
                      () => {
                        stack.bind(n, l, j);
                        pop();
                        pop();
                      },
                      undefined,
                      { icon: tint(l) },
                    ),
                  ),
              });
            },
            stack.code(l),
            { icon: tint(l) },
          ),
        ),
    });
  }
  function controls(editing = false) {
    let rollback = stack.checkpoint();
    const keys = stack.banks.flatMap((b) => b.keys);
    function list(): Row[] {
      return [
        row(editing ? 'DONE' : 'EDIT', () => {
          if (!editing) rollback = stack.checkpoint();
          editing = !editing;
          refresh();
        }),
        row('+ BIND CONTROL', () => {
          push({
            title: 'PICK CONTROL',
            rows: () =>
              keys.map((n) =>
                row(
                  stack.controlName(n),
                  () => {
                    pop();
                    binding(n);
                  },
                  stack.assigned(n) < 0 ? '' : 'BOUND',
                ),
              ),
          });
        }),
        ...keys.flatMap((n) => {
          const l = stack.assigned(n);
          if (l < 0) return [];
          const j = stack.layers[l].links[n];
          const summary = stack.name(l) + ' · ' + (j === -2 ? 'CYCLE' : stack.code(l, j));
          return [
            row(
              stack.controlName(n),
              () => {
                if (editing) binding(n);
                else {
                  stack.use(n);
                  refresh();
                }
              },
              summary,
              { icon: tint(l) },
            ),
            ...(editing
              ? [
                  row(
                    '− REMOVE ' + stack.controlName(n),
                    () => {
                      stack.bind(n);
                      refresh();
                    },
                    undefined,
                    { follows: 'destroys' as const },
                  ),
                ]
              : []),
          ];
        }),
      ];
    }
    push({
      title: 'CONTROLS',
      rows: list,
      full: true,
      cancel: () => {
        if (editing) rollback();
      },
    });
  }
  function quick() {
    push({
      title: 'Q MENU',
      quick: true,
      rows: () => [
        ...stack.layers.flatMap((a, l) =>
          a.tile
            ? [
                row(stack.name(l), () => choose(l), slot(l), {
                  turn: (by) => stack.step(l, by),
                  place: { l },
                }),
              ]
            : [],
        ),
        row('MANAGE LAYERS', overview),
      ],
    });
  }
  function action(item: RecipeItem) {
    if (typeof item === 'number') {
      choose(item);
      return true;
    }
    switch (item) {
      case 'quick':
        quick();
        break;
      case 'combined':
        copy();
        break;
      case 'stack':
        stack.select(stack.target());
        overview();
        break;
      case 'control':
        controls();
        break;
      case 'move':
        edit();
        break;
      case 'open':
        library();
        break;
      default:
        return false;
    }
    return true;
  }
  const view = createMemo<EditorLayers>(() => {
    const s = state(),
      l = stack.target();
    const comparison = stack.compose(stack.solo() ? 'all' : without() ? 'without' : 'saved');
    return {
      panel: !!page(),
      active: stack.layers.map((_, i) => stack.mark(i)),
      rows: stack.compose().rows,
      solo: stack.solo() ? stack.code(l) : '',
      choose,
      step,
      manage: overview,
      quick,
      inspect,
      action,
      confirm: () => send('ok'),
      comparison:
        s.compare && stack.active(l)
          ? {
              ...comparison,
              label: stack.solo() ? 'STACK' : without() ? 'NO ' + stack.code(l) : 'SAVED',
            }
          : undefined,
    };
  });
  function update(next: UnifiedState) {
    if (!next.compare) setWithout(false);
    setState(stack.update(state(), next));
  }
  function tap(i: number) {
    const r = rows()[i];
    if (!r || r.disabled) return;
    setFocus(i);
    tapped = i;
    try {
      r.run();
    } finally {
      tapped = undefined;
    }
  }
  function turn(i: number, by: number) {
    const r = rows()[i];
    if (!r?.turn || r.disabled) return;
    setFocus(i);
    r.turn(by);
    refresh();
  }
  function send(key: Input) {
    const s = state(),
      p = page(),
      k = naming();
    if (k) {
      if (key !== 'layers' && key !== 'compare' && key !== 'fn1') type(press(k, key));
      return;
    }
    if (p) {
      const selected = rows()[focus()];
      if (key === 'back' || key === 'q' || (key === 'left' && !selected?.turn)) pop(true);
      else if (key === 'fn' && p.done) p.done();
      else if (key === 'ok' || (key === 'right' && !selected?.turn)) tap(focus());
      else if (
        key === 'up' ||
        key === 'down' ||
        (!selected?.turn && (key === 'dial-' || key === 'dial+'))
      )
        point(focus() + (key === 'up' || key === 'dial-' ? -1 : 1));
      else if (key === 'left' || key === 'right' || key === 'dial-' || key === 'dial+')
        turn(focus(), key === 'left' || key === 'dial-' ? -1 : 1);
      return;
    }
    const free =
      !s.picker &&
      !s.keyboard &&
      !s.qr &&
      !s.ask &&
      !s.wbShift.open &&
      !s.switchModal &&
      !s.reflectModal &&
      !s.numbers &&
      !s.pad &&
      !s.cropAdjust &&
      !s.control;
    if (free && key === 'q' && !s.compare) {
      quick();
      return;
    }
    if (free && s.focus.kind === 'recipe' && typeof s.focus.item !== 'number' && key === 'right') {
      send('ok');
      return;
    }
    if (free && key === 'fn' && s.focus.kind === 'setting' && s.focus.id !== 'wb') {
      inspect(s.focus.id);
      return;
    }
    if (
      free &&
      s.focus.kind === 'recipe' &&
      typeof s.focus.item === 'number' &&
      ['left', 'right', 'dial-', 'dial+'].includes(key)
    ) {
      step(s.focus.item, key === 'left' || key === 'dial-' ? -1 : 1);
      return;
    }
    if (key === 'layers' || key === 'compare' || key === 'fn1') {
      if (!free) return;
      if (key === 'layers') overview();
      else if (key === 'compare') update(press(s, 'q'));
      else {
        stack.use(0);
        refresh();
      }
      return;
    }
    if (key === 'ok' && s.focus.kind === 'recipe' && free && action(s.focus.item)) return;
    update(press(s, key));
  }
  function showExample(hash: string) {
    if (hash === '#compare') {
      editImage(stack.layers.length - 1, false);
      setWithout(true);
      setState((s) => ({ ...s, compare: { b: 'opened', split: 0.5 } }));
    } else if (hash === '#layers') overview();
    else if (hash === '#edit') edit();
    else if (hash === '#quick') quick();
    else if (hash === '#controls' || hash === '#controls-edit') controls(hash === '#controls-edit');
    else if (hash === '#edited') {
      const l = stack.layers.length - 1;
      stack.change(stack.active(l), 4, 2);
      editImage(l, false);
      setState((s) => ({ ...s, focus: { kind: 'setting', id: 'color' }, scrollTo: 'color' }));
    } else return;
    if (!props.example) root.scrollIntoView({ block: 'start' });
  }
  onSettled(() =>
    untrack(() => {
      if (!props.example && new URLSearchParams(location.search).has('base')) {
        stack = createLayers(initial, true);
        refresh();
      }
      showExample(props.example ? '#' + props.example : location.hash);
    }),
  );
  const candidate = () => rows()[focus()]?.candidate;
  const picture = createMemo(() => {
    const proposed = candidate();
    if (proposed) {
      const { recipe, film, filmId } = stack.compose('live', proposed);
      return { ...state(), recipe, film, filmId, filmOnly: false, compare: null };
    }
    const r = page()?.preview;
    return r ? stack.preview(state(), r) : state();
  });
  const screen = () => (
    <ThemedScreen
      theme={designLook().look}
      glass={designLook()}
      accent={SWATCHES[DEFAULT_ACCENTS.rec]}
    >
      <UnifiedEditor
        s={picture()}
        set={(next) => {
          if (!page()) update(next);
        }}
        layers={view()}
      />
      <Show when={candidate()}>
        {(c) => (
          <Show when={stack.layers[c().layer].active !== c().slot}>
            <div class="layer-audition">
              <Badge>PREVIEW</Badge>
              {slot(c().layer, c().slot)}
            </div>
          </Show>
        )}
      </Show>
      <Show when={page()?.preview}>
        {(r) => (
          <div class="layer-audition">
            <Badge>PREVIEW</Badge> {r().name}
          </div>
        )}
      </Show>
      <Show when={page()}>
        <div
          class={page()?.full ? 'layer-panel layer-full' : 'layer-panel'}
          ref={(el) =>
            installGrip(el, rows, scroll, setScroll, point, (from, to) => {
              if (from.j === undefined) stack.moveLayer(from.l, to.l);
              else
                stack.moveSlot(
                  from.l,
                  from.j,
                  to.l,
                  Math.min(
                    to.j ?? 0,
                    stack.layers[to.l].slots.length -
                      Number(from.l === to.l || stack.layers[to.l].slots.length === 10),
                  ),
                );
              refresh();
            })
          }
        >
          <Show
            when={page()?.quick}
            fallback={
              <MenuView
                room={room()}
                menu={menu()}
                focus={String(focus())}
                scroll={scroll()}
                scrolled={setScroll}
                tap={(id) => tap(+id)}
                legend={[
                  { cap: 'ok', label: 'SELECT' },
                  ...(page()?.done ? [{ cap: 'fn' as const, label: 'DONE' }] : []),
                  { cap: 'back', label: page()?.done ? 'CANCEL' : 'BACK' },
                ]}
                send={(k) => {
                  if (k === 'ok' || k === 'back' || k === 'fn') send(k);
                }}
              />
            }
          >
            <TitleBar title="Q MENU" />
            <div class="layer-tiles">
              <For each={rows()}>
                {(r, i) => {
                  if (!r.place)
                    return (
                      <button
                        class="k-row"
                        data-focus={focus() === i() ? '' : undefined}
                        onClick={overview}
                      >
                        {r.label}
                      </button>
                    );
                  const l = r.place.l;
                  return (
                    <div class="k-row layer-tile" data-focus={focus() === i() ? '' : undefined}>
                      <button onClick={() => turn(i(), -1)}>‹</button>
                      <button onClick={() => tap(i())}>
                        <Badge style={{ color: stack.color(l) }}>{r.label}</Badge>
                        <strong>
                          {r.detail}
                          {stack.active(l)?.draft.size ? <EditedDot /> : null}
                        </strong>
                      </button>
                      <button onClick={() => turn(i(), 1)}>›</button>
                    </div>
                  );
                }}
              </For>
            </div>
            <LegendBar
              legend={[
                { cap: 'left-right', label: 'SLOT' },
                { cap: 'ok', label: 'OPEN' },
                { cap: 'back', label: 'BACK' },
              ]}
              send={(k) => {
                if (k === 'left' || k === 'right' || k === 'ok' || k === 'back') send(k);
              }}
            />
          </Show>
        </div>
      </Show>
      <Show when={naming()}>
        {(k) => <Keyboard layer={layerName} s={k()} t={k().keyboard!} update={type} />}
      </Show>
    </ThemedScreen>
  );
  if (props.example) return screen();
  return (
    <div class="mx-auto max-w-[720px]" ref={(el) => (root = el)}>
      <Fit>{screen()}</Fit>
      <CameraKeys<Input>
        send={send}
        keys={[
          ...PROTOTYPE_KEYS,
          { key: 'layers', label: 'LAYERS' },
          { key: 'compare', label: 'A|B' },
          { key: 'fn1', label: 'Fn1' },
        ]}
      />
    </div>
  );
}

// Capture only a grip. Ordinary drags still belong to the kit's menu scroller.
function installGrip(
  el: HTMLElement,
  rows: () => Row[],
  scroll: () => number,
  setScroll: (n: number) => void,
  point: (n: number) => void,
  move: (from: NonNullable<Row['place']>, to: NonNullable<Row['place']>) => void,
) {
  el.addEventListener(
    'pointerdown',
    (e) => {
      const grip = (e.target as Element).closest('.layer-grip');
      if (!grip) return;
      const source = grip.closest<HTMLElement>('[data-i]')!;
      const from = rows()[Number(source.dataset.i)].place!;
      e.stopPropagation();
      el.setPointerCapture(e.pointerId);
      source.dataset.dragging = '';
      const box = el.querySelector('.k-rows')!.getBoundingClientRect();
      let x = e.clientX,
        y = e.clientY,
        destination: HTMLElement | null = null;
      function track() {
        const edge = box.height / 9;
        const dy = y < box.top + edge ? -1 : y > box.bottom - edge ? 1 : 0;
        if (dy) setScroll(Math.max(0, Math.min(rows().length * 57 - 390, scroll() + dy * 8)));
        const target =
          document
            .elementFromPoint(x, Math.max(box.top + 2, Math.min(box.bottom - 2, y)))
            ?.closest<HTMLElement>('[data-i]') ?? null;
        if (destination) delete destination.dataset.drop;
        destination =
          target && el.contains(target) && rows()[Number(target.dataset.i)]?.place ? target : null;
        if (destination) destination.dataset.drop = '';
      }
      const timer = window.setInterval(() => {
        if (!el.isConnected) clearInterval(timer);
        else track();
      }, 24);
      el.onpointermove = (event) => {
        x = event.clientX;
        y = event.clientY;
        track();
      };
      el.onpointerup = el.onpointercancel = (event) => {
        clearInterval(timer);
        el.onpointermove = el.onpointerup = el.onpointercancel = null;
        delete source.dataset.dragging;
        if (!destination) return;
        delete destination.dataset.drop;
        if (event.type === 'pointerup' && source !== destination) {
          const index = Number(destination.dataset.i);
          move(from, rows()[index].place!);
          point(index);
        }
      };
    },
    true,
  );
}
