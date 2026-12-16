import { Show, createMemo, createSignal, onSettled, untrack } from 'solid-js';
import { MenuView, followFocus } from '../../../design/kit/menu';
import { Badge } from '../../../design/kit/pieces';
import type { Menu } from '../../../design/kit/terms';
import { ThemedScreen } from '../../../design/kit/theme';
import { designLook } from '../../../design/looks';
import { SWATCHES, DEFAULT_ACCENTS } from '../../../design/themes';
import { Fit, CameraKeys, PROTOTYPE_KEYS, type CameraKey } from '../../../design/screen';
import {
  createInitialState,
  RECIPE_SETTINGS,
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
import { ShootingPanel, type PanelRow, type PanelKind } from './shooting-panel';
import './layers.css';
import { Organizer, type ListMode, type Place, type OrganizerAction } from './organizer';

type Row = PanelRow & {
  candidate?: { layer: number; slot: number };
  section?: string;
  turn?: (by: number) => void;
};
type Page = {
  preview?: LayerRecipe;
  screen?: 'shooting' | 'playback';
  title: string;
  rows: () => Row[];
  full?: boolean;
  cancel?: () => void;

  panel?: PanelKind;
  configure?: () => void;
  editing?: () => boolean;
};
type Input = CameraKey | 'menu' | 'layers' | 'compare' | 'fn1';
const row = (label: string, run: () => void, detail?: string, extra?: Partial<Row>): Row => ({
  term: 'action',
  id: '',
  label,
  run,
  detail,
  ...extra,
});

export type LayerExample =
  | 'shooting'
  | 'pending'
  | 'library'
  | 'favorites'
  | 'raw'
  | 'recipe'
  | 'quick'
  | 'edited'
  | 'layers'
  | 'compare'
  | 'controls';
export function LayerCamera(props: { example?: LayerExample }) {
  const initial = createInitialState();
  let camera = createLayers(initial);
  let stack = camera;
  // Entering a different editor starts a fresh viewport. In particular the
  // outgoing recipe section must not animate above the incoming setting.
  const [session, setSession] = createSignal(1);
  const newView = () => setSession((n) => n + 1);
  const [context, setContext] = createSignal<EditorLayers['context']>('live');
  const [list, setList] = createSignal<{ mode: ListMode; assign?: LayerRecipe; start?: Place }>();
  let listKey: (k: CameraKey) => void;
  let hiddenRecipes = new Set<LayerRecipe>();
  const hidden = () => hiddenRecipes;
  const setHidden = (recipes: Set<LayerRecipe>) => {
    hiddenRecipes = recipes;
  };
  let ownerName = 'Camera owner',
    ownerUrl = '';
  const globalSettings = new Set<number>();
  let liveState = camera.project(initial);
  let origin: Place | undefined;
  const asShot = createInitialState({ mode: 'raw', crop: 1, slot: '', recipeName: 'AS SHOT' });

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
  let lastLayerId: number | undefined;
  function focusRow(i: number, item: Row) {
    if (item.layer) lastLayerId = item.layer.id;
    setFocus(i);
  }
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
    focusRow(n, list[n]);
    if (!p.panel)
      setScroll(followFocus(layout(p, list), String(n), offset, p.full ? 'full' : 'column'));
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
    if (context() === 'recipe') {
      overview();
      return;
    }
    if (context() === 'raw') {
      const a = stack.layers[l];
      push(
        {
          title: stack.name(l),
          rows: () =>
            [-1, ...a.slots.keys()].map((j) =>
              row(
                slot(l, j),
                () => {
                  stack.activate(l, j);
                  pop();
                },
                undefined,
                { checked: a.active === j, icon: tint(l), candidate: { layer: l, slot: j } },
              ),
            ),
        },
        a.active + 1,
      );
      return;
    }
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
    newView();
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
    if (context() === 'raw') {
      overview();
      return;
    }
    const i = ids.indexOf(id);
    if (i < 0) return;
    const winner = stack.owners(i).at(-1);
    const current = stack.value(i);
    const saved = winner === undefined ? undefined : stack.active(winner);
    push({
      title: stack.labels[i] + '  ' + current,
      full: true,
      rows: () => {
        // Keep all destinations together so the photographer can compare values
        // before committing an edit. Secondary actions follow in the same order.
        const actions: Row[] = [],
          remove: Row[] = [],
          solo: Row[] = [];
        for (let l = stack.layers.length - 1; l >= 0; l--) {
          const r = stack.active(l);
          if (!r) continue;
          const included = r.included.has(i),
            code = stack.code(l);
          const value = included ? stack.value(i, l) : current;
          const auto = included && state().recipeAutoUpdate;
          const verb = r.protected
            ? 'PROTECTED'
            : auto
              ? 'INCLUDED IN'
              : included
                ? 'SAVE TO'
                : 'INCLUDE IN';
          const label = [
            verb + ' ' + code + (r.draft.has(i) ? ' •' : ''),
            l === winner ? 'WINS' : '',
            r.name,
          ]
            .filter(Boolean)
            .join(' · ');
          actions.push(
            row(
              label,
              () => {
                if (included) stack.saveSetting(r, i);
                else stack.include(r, i, true);
                pop();
              },
              auto || r.protected || value === current ? value : value + ' → ' + current,
              { icon: tint(l), disabled: r.protected || auto },
            ),
          );
          if (!included) continue;
          remove.push(
            row(
              'REMOVE FROM ' + code,
              () => {
                stack.include(r, i, false);
                pop();
              },
              r.name,
              { icon: tint(l), disabled: r.protected },
            ),
          );
          if (context() === 'live') {
            const only = stack.solo() && stack.target() === l;
            solo.push(
              row(only ? 'SHOW STACK' : 'SOLO ' + code, () => editImage(l, !only), r.name, {
                icon: tint(l),
              }),
            );
          }
        }
        if (remove.length) remove[0].section = 'SETTING CONTROL';
        if (solo.length) solo[0].section = 'PREVIEW';
        actions.push(...remove, ...solo);
        if (saved?.draft.has(i))
          actions.unshift(
            row(
              'REVERT ' + stack.labels[i],
              () => {
                stack.revert(i);
                pop();
              },
              stack.options[i][saved.values[i]],
            ),
          );
        if (!actions.length) actions.push(row('ALL LAYERS OFF', overview, 'SELECT CUSTOM SETTING'));
        return actions;
      },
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
      created.author = ownerName;
      openRecipe(created);
    });
  }
  function library(pick: (r: LayerRecipe) => void) {
    push({
      title: 'LIBRARY',
      full: true,
      rows: () => [
        row('NEW RECIPE', () => rename('', (name) => pick(camera.recipe(name, {})))),
        ...camera.library.map((r) => row(r.name, () => pick(r), r.included.size + ' SETTINGS')),
      ],
    });
  }
  function showList(mode: ListMode, assign?: LayerRecipe, start?: Place) {
    setList({ mode, assign, start });
  }
  function places(r: LayerRecipe) {
    showList('assign', r);
  }

  function dismissList() {
    const browsing = list()?.mode === 'browse';
    setList(undefined);
    refresh();
    if (browsing) shooting();
  }
  function removeRow(place: Place) {
    const { l, j } = place;
    if (j === undefined && l === 0) return;
    const label = j === undefined ? camera.name(l) : camera.code(l, j);
    push({
      title: 'REMOVE ' + label + '?',
      rows: () => [
        row('CANCEL', () => pop()),
        row(
          'REMOVE',
          () => {
            if (j === undefined) camera.removeLayer(l);
            else camera.remove(l, j);
            pop();
          },
          undefined,
          { follows: 'destroys' },
        ),
      ],
    });
  }
  function openRow({ l, j }: Place) {
    const a = camera.layers[l],
      mode = list()?.mode;
    if (j === undefined) {
      push({
        title: camera.name(l),
        rows: () => [
          row('RENAME LAYER', () =>
            rename(
              camera.name(l),
              (name) => {
                a.name = name;
                pop();
              },
              true,
            ),
          ),
          row(
            'Q TILE',
            () => {
              a.tile = !a.tile;
              refresh();
            },
            a.tile ? 'ON' : 'OFF',
          ),
          ...(l
            ? [
                row(
                  'REMOVE LAYER',
                  () => {
                    camera.removeLayer(l);
                    pop();
                  },
                  undefined,
                  { follows: 'destroys' },
                ),
              ]
            : []),
        ],
      });
      return;
    }
    const r = a.slots[j];
    if (mode === 'browse') {
      openRecipe(r, { l, j });
      return;
    }
    const assigned = list()?.assign;
    if (assigned) {
      a.slots[j] = assigned;
      dismissList();
      return;
    }
  }
  function append(l: number, newLayer: boolean) {
    const assign = list()?.assign;
    function add(r: LayerRecipe) {
      camera.insert(l, newLayer ? 0 : camera.layers[l].slots.length, r, newLayer);
      if (assign) dismissList();
      else pop();
    }
    if (assign) add(assign);
    else library(add);
  }
  function live() {
    newView();
    if (stack === camera) liveState = state();
    stack = camera;
    setContext('live');
    setList(undefined);
    close();
    setState(camera.project({ ...liveState, mode: 'live', compare: null, filmOnly: false }));
  }
  function confirmAuto() {
    const on = !state().recipeAutoUpdate;
    function apply() {
      stack.setAuto(on);
      refresh();
    }
    const scope = context() === 'recipe' ? [stack.active(0)] : camera.library;
    if (on && scope.some((r) => r.draft.size && !r.protected)) {
      push({
        title: 'SAVE PENDING EDITS?',
        full: true,
        rows: () => [
          row('CANCEL', () => pop()),
          row('SAVE ALL AND ENABLE AUTO UPDATE', () => {
            apply();
            pop();
          }),
        ],
      });
    } else apply();
  }
  function drafts(save: boolean) {
    const dirty = camera.library.filter((r) => r.draft.size && (!save || !r.protected));
    const verb = save ? 'SAVE' : 'RESET';
    const apply = save ? camera.commit : camera.reset;
    push({
      title: verb + ' CHANGES',
      full: true,
      rows: () => [
        ...dirty.map((r) =>
          row(
            verb + ' · ' + r.name,
            () => {
              apply(r);
              pop();
            },
            camera
              .assignments(r)
              .map((a) => a.code)
              .join(' '),
          ),
        ),
        dirty.length
          ? row(verb + ' ALL', () => {
              dirty.forEach(apply);
              pop();
            })
          : row('NO PENDING CHANGES', () => pop()),
      ],
    });
  }
  function layerRow(l: number): Row {
    const m = camera.mark(l);
    return row(m.name, () => choose(l), slot(l), {
      solo: camera.solo() && l === camera.target(),
      muted: camera.solo() && l !== camera.target(),
      layer: { ...m, name: camera.solo() && l === camera.target() ? 'SOLO · ' + m.name : m.name },
      turn: (by) => camera.step(l, by),
      hold: () => {
        if (camera.active(l)) {
          camera.select(l, !(camera.solo() && camera.target() === l));
          refresh();
        } else choose(l);
      },
    });
  }
  function settingRow(id: string, short?: string): Row {
    const i = ids.indexOf(id),
      setting = RECIPE_SETTINGS.find((s) => s.id === id);
    const n = camera.options[i].length;
    const open = () => {
      if (!setting && id !== 'film') {
        push(
          {
            title: camera.labels[i],
            rows: () =>
              camera.options[i].map((v, j) =>
                row(
                  v,
                  () => {
                    camera.setValue(i, j);
                    pop();
                  },
                  undefined,
                  { checked: camera.current(i) === j },
                ),
              ),
          },
          camera.current(i),
        );
        return;
      }
      close();
      newView();
      setState((s) => ({
        ...s,
        filmOnly: false,
        compare: null,
        inside: false,
        focus: setting ? { kind: 'setting', id } : { kind: 'film-tiles' },
        collapsed: {
          ...s.collapsed,
          recipe: true,
          film: true,
          color: false,
          light: false,
          detail: false,
          effects: false,
        },
        scrollTo: setting?.group ?? 'film',
      }));
    };
    return row(short ?? camera.labels[i], open, camera.value(i), {
      owners: camera.contributors(i),
      setting: id,
      hold: () => inspect(id),
      turn: (by) => camera.setValue(i, (camera.current(i) + by + n) % n),
    });
  }
  function shooting() {
    live();
    const lead = ['color', 'wb', 'highlight', 'shadow', 'sharp'];
    const rest = ids.filter((id) => !lead.includes(id));
    push(
      {
        title: 'SHOOTING MENU',
        screen: 'shooting',
        panel: 'shooting',
        full: true,
        configure: confirmAuto,
        rows: () => [
          ...lead.map((id) => settingRow(id)),
          row(
            'EDIT/SAVE CUSTOM SETTING',
            () => {
              pop();
              showList('browse');
            },
            undefined,
            { follows: 'opens' },
          ),
          row('SELECT CUSTOM SETTING', overview, undefined, { follows: 'opens' }),
          row('LIBRARY', browseLibrary, undefined, { follows: 'opens' }),
          row('CONTROLS', () => controls(), undefined, { follows: 'opens' }),
          row('AUTO UPDATE', confirmAuto, state().recipeAutoUpdate ? 'ON' : 'OFF'),
          row('SAVE CHANGES', () => drafts(true), undefined, { section: 'CUSTOM SETTINGS' }),
          row('RESET CHANGES', () => drafts(false)),
          row('SAVE COMBINED AS NEW', () => copy()),
          row('SETTING CONTROL', () => {
            if (!camera.layers.some((_, l) => camera.active(l))) return overview();
            push({
              title: 'SETTING CONTROL',
              rows: () =>
                camera.layers.flatMap((_, l) =>
                  camera.active(l)
                    ? [
                        row(slot(l), () => membership(camera.active(l)), undefined, {
                          icon: tint(l),
                        }),
                      ]
                    : [],
                ),
            });
          }),
          ...rest.map((id) => ({
            ...settingRow(id),
            section:
              id === 'film'
                ? 'IMAGE QUALITY'
                : id === 'iso'
                  ? 'SHOOTING'
                  : id === 'fxblue'
                    ? 'EFFECTS'
                    : undefined,
          })),
        ],
      },
      0,
    );
  }
  function openRecipe(r: LayerRecipe, from?: Place) {
    if (stack === camera) liveState = state();
    origin = from;
    setList(undefined);
    close();
    newView();
    stack = createLayers(initial, true, {
      kind: 'recipe',
      recipe: r,
      slots: () => camera.assignments(r).map((a) => a.code),
      hidden: () => hidden().has(r),
      code: from ? camera.code(from.l, from.j) : 'LIBRARY',
    });
    setContext('recipe');
    setState(enterSection(stack.project(initial), 'recipe'));
  }
  function raw() {
    if (stack === camera) liveState = state();
    setList(undefined);
    close();
    newView();
    stack = createLayers(asShot, true, {
      kind: 'raw',
      layers: camera.layers,
      library: camera.library,
    });
    setContext('raw');
    setState(enterSection(stack.project(asShot), 'recipe'));
  }
  function playback() {
    if (context() !== 'live') {
      live();
      return;
    }
    push({ title: 'PLAYBACK', screen: 'playback', rows: () => [row('EDIT', raw, 'DSCF0412.RAF')] });
  }
  const filmFor = (r: LayerRecipe) => state().films[r.draft.get(0) ?? r.values[0]];
  const filmName = (r: LayerRecipe) => filmFor(r).name;
  const monochrome = (r: LayerRecipe) => /acros|mono/i.test(filmFor(r).name);
  function libraryRows(title: string, recipes: () => LayerRecipe[]) {
    push({
      title,
      full: true,
      panel: 'library',
      configure: () => {
        close();
        showList('browse');
      },
      rows: () => {
        const entries = recipes();
        return entries.length
          ? entries.map((r) =>
              row(
                r.name + (r.draft.size ? ' •' : ''),
                () => openRecipe(r),
                r.author || 'NO AUTHOR',
                {
                  owners: camera.assignments(r),
                  hold: () => applyFavorite(r),
                },
              ),
            )
          : [row('NO RECIPES', () => pop())];
      },
    });
  }
  function browseLibrary() {
    libraryRows('BY NAME', () =>
      camera.library.filter((r) => !hidden().has(r)).sort((a, b) => a.name.localeCompare(b.name)),
    );
  }
  function groupLibrary(byFilm: boolean) {
    const name = byFilm ? filmName : (r: LayerRecipe) => r.author || 'NO AUTHOR';
    push({
      title: byFilm ? 'BY FILM SIMULATION' : 'BY AUTHOR',
      full: true,
      rows: () => {
        const visible = camera.library.filter((r) => !hidden().has(r));
        const groups = [...new Set(visible.map(name))].sort((a, b) => a.localeCompare(b));
        return groups.length
          ? groups.map((g) =>
              row(
                g,
                () =>
                  libraryRows(g, () =>
                    camera.library.filter((r) => !hidden().has(r) && name(r) === g),
                  ),
                String(visible.filter((r) => name(r) === g).length),
              ),
            )
          : [row('NO RECIPES', () => pop())];
      },
    });
  }
  function settingControl() {
    push({
      title: 'SETTING CONTROL',
      full: true,
      rows: () =>
        camera.labels.map((name, i) =>
          row(
            name,
            () => {
              camera.setGlobal(i, !globalSettings.has(i));
              if (globalSettings.has(i)) globalSettings.delete(i);
              else globalSettings.add(i);
              refresh();
            },
            globalSettings.has(i) ? 'GLOBAL' : 'FROM CUSTOM SETTING',
          ),
        ),
    });
  }
  function rootActions(after = false): OrganizerAction[] {
    const heading = (id: string, label: string): OrganizerAction => ({
      id,
      label,
      section: true,
      run: () => {},
    });
    const action = (
      id: string,
      label: string,
      run: () => void,
      detail?: string,
      disabled = false,
    ): OrganizerAction => ({ id, label, run, detail, disabled });
    const visible = () => camera.library.filter((r) => !hidden().has(r));
    if (!after)
      return [
        heading('current', 'CURRENT'),
        ...camera.layers.flatMap((_, l) =>
          camera.active(l)
            ? [
                {
                  ...action(
                    'current-' + l,
                    'LAYER ' + (l + 1) + ' ' + camera.name(l),
                    () => openRecipe(camera.active(l), { l, j: camera.layers[l].active }),
                    camera.active(l).name + (camera.active(l).draft.size ? ' •' : ''),
                  ),
                  color: camera.color(l),
                },
              ]
            : [],
        ),
        ...(!camera.layers.some((_, l) => camera.active(l))
          ? [action('none', 'NONE', () => {}, undefined, true)]
          : []),
        action('save-new', 'SAVE CURRENT AS NEW', () => copy()),
        action('auto', 'AUTO-UPDATE CURRENT', confirmAuto, state().recipeAutoUpdate ? 'ON' : 'OFF'),
        action(
          'unselect',
          'UNSELECT',
          () => {
            camera.layers.forEach((a) => (a.active = -1));
            refresh();
          },
          undefined,
          !camera.layers.some((_, l) => camera.active(l)),
        ),
        heading('favorites', 'FAVORITES'),
      ];
    return [
      heading('library', 'LIBRARY'),
      action(
        'mine',
        'MY RECIPES',
        () => libraryRows('MY RECIPES', () => visible().filter((r) => r.author === ownerName)),
        String(visible().filter((r) => r.author === ownerName).length),
      ),
      action('by-name', 'BY NAME', browseLibrary, String(visible().length)),
      action('by-film', 'BY FILM SIMULATION', () => groupLibrary(true)),
      action('by-author', 'BY AUTHOR', () => groupLibrary(false)),
      action(
        'color',
        'ANY COLOR',
        () => libraryRows('ANY COLOR', () => visible().filter((r) => !monochrome(r))),
        String(visible().filter((r) => !monochrome(r)).length),
      ),
      action(
        'mono',
        'ANY MONOCHROME',
        () => libraryRows('ANY MONOCHROME', () => visible().filter(monochrome)),
        String(visible().filter(monochrome).length),
      ),
      action(
        'custom-film',
        'USES CUSTOM FILM',
        () =>
          libraryRows('USES CUSTOM FILM', () =>
            visible().filter((r) => !!(r.filmDraft || r.film || filmFor(r).isCard)),
          ),
        String(visible().filter((r) => !!(r.filmDraft || r.film || filmFor(r).isCard)).length),
      ),
      action(
        'hidden',
        'HIDDEN',
        () => libraryRows('HIDDEN', () => camera.library.filter((r) => hidden().has(r))),
        String(hidden().size),
      ),
      action(
        'erase-hidden',
        'ERASE HIDDEN',
        () =>
          push({
            title: 'ERASE HIDDEN?',
            rows: () => [
              row('CANCEL', () => pop()),
              row(
                'ERASE',
                () => {
                  for (let l = 0; l < camera.layers.length; l++)
                    for (let j = camera.layers[l].slots.length - 1; j >= 0; j--)
                      if (hidden().has(camera.layers[l].slots[j])) camera.remove(l, j);
                  camera.library.splice(
                    0,
                    camera.library.length,
                    ...camera.library.filter((r) => !hidden().has(r)),
                  );
                  setHidden(new Set<LayerRecipe>());
                  pop();
                },
                undefined,
                { follows: 'destroys' },
              ),
            ],
          }),
        undefined,
        !hidden().size,
      ),
      action('setting-control', 'SETTING CONTROL', settingControl),
      action(
        'author-info',
        'ENTER AUTHOR INFO',
        () =>
          push({
            title: 'ENTER AUTHOR INFO',
            rows: () => [
              row(
                'NAME',
                () =>
                  rename(ownerName, (v) => {
                    ownerName = v;
                    refresh();
                  }),
                ownerName,
              ),
              row(
                'URL',
                () =>
                  rename(ownerUrl, (v) => {
                    ownerUrl = v;
                    refresh();
                  }),
                ownerUrl,
              ),
            ],
          }),
        ownerName,
      ),
    ];
  }
  function applyFavorite(r: LayerRecipe) {
    const assigned = camera.assignments(r);
    if (!assigned.length) {
      close();
      places(r);
      return;
    }
    push({
      title: r.name,
      full: true,
      rows: () =>
        assigned.map((a) =>
          row(
            'APPLY ' + a.code,
            () => {
              camera.activate(a.l, a.j);
              camera.select(a.l);
              shooting();
            },
            a.name,
            {
              icon: () => <span class="layer-swatch" style={{ background: a.color }} />,
              checked: a.active,
            },
          ),
        ),
    });
  }
  function leaveEditor() {
    const here = context();
    live();
    if (here === 'recipe') {
      showList('browse', undefined, origin);
      if (!origin) browseLibrary();
    } else if (here === 'live') shooting();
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
    function configure() {
      if (!editing) rollback = stack.checkpoint();
      editing = !editing;
      refresh();
    }
    function bind() {
      push({
        title: 'PICK CONTROL',
        full: true,
        rows: () =>
          camera.banks.flatMap((bank) =>
            bank.keys.map((n, i) =>
              row(
                camera.controlName(n),
                () => {
                  pop();
                  binding(n);
                },
                camera.assigned(n) < 0 ? '' : 'BOUND',
                { section: i === 0 ? bank.name : undefined },
              ),
            ),
          ),
      });
    }
    push(
      {
        title: 'CONTROLS',
        panel: 'controls',
        full: true,
        editing: () => {
          state();
          return editing;
        },
        configure,
        cancel: () => {
          if (editing) rollback();
        },
        rows: () => [
          ...camera.layers.map((_, l) => layerRow(l)),
          row('+ BIND CONTROL', bind),
          ...camera.banks.flatMap((bank) =>
            bank.keys
              .filter((n) => camera.assigned(n) >= 0)
              .map((n, i) => {
                const l = camera.assigned(n),
                  a = camera.layers[l],
                  j = a.links[n];
                const move = (to: number) => {
                  if (!bank.keys.includes(to) || n === to) return;
                  const dest = bank.keys.indexOf(to);
                  bank.keys.splice(bank.keys.indexOf(n), 1);
                  bank.keys.splice(dest, 0, n);
                  const pageNow = page();
                  if (pageNow)
                    point(
                      items(pageNow).findIndex((r) => r.binding === n),
                      pageNow,
                    );
                  refresh();
                };
                return row(
                  camera.controlName(n),
                  () => {
                    if (editing) binding(n);
                    else {
                      camera.use(n);
                      refresh();
                    }
                  },
                  camera.name(l) + ' · ' + (j === -2 ? 'CYCLE' : j < 0 ? 'OFF' : a.slots[j].name),
                  {
                    binding: n,
                    owners: [
                      {
                        ...camera.mark(l, j === -2 ? a.active : j),
                        active: j === -2 || j === a.active,
                      },
                    ],
                    checked: j === a.active,
                    section: i === 0 ? bank.name : undefined,
                    hold: editing ? undefined : () => binding(n),
                    turn: editing
                      ? (by) => {
                          const bound = bank.keys.filter((k) => camera.assigned(k) >= 0);
                          const to = bound[i + by];
                          if (to !== undefined) move(to);
                        }
                      : undefined,
                    mapping: editing ? undefined : () => binding(n),
                    moveBinding: editing ? move : undefined,
                    remove: editing
                      ? () =>
                          push({
                            title: 'REMOVE ' + camera.controlName(n) + '?',
                            rows: () => [
                              row('CANCEL', () => pop()),
                              row(
                                'REMOVE',
                                () => {
                                  camera.bind(n);
                                  pop();
                                },
                                undefined,
                                { follows: 'destroys' },
                              ),
                            ],
                          })
                      : undefined,
                  },
                );
              }),
          ),
          ...['color', 'wb', 'shadow'].map((id, i) => ({
            ...settingRow(id),
            section: i === 0 ? 'IMAGE QUALITY' : undefined,
          })),
        ],
      },
      camera.layers.length,
    );
  }
  function configureTiles() {
    push({
      title: 'Q TILES',
      full: true,
      rows: () =>
        camera.layers.map((a, l) =>
          row(
            camera.name(l),
            () => {
              a.tile = !a.tile;
              refresh();
            },
            slot(l),
            { checked: a.tile, icon: tint(l) },
          ),
        ),
    });
  }
  function quick() {
    const short = [
      'FILM',
      'WB',
      'H TONE',
      'S TONE',
      'COLOR',
      'SHARP',
      'NR',
      'DR',
      'GRAIN',
      'CHROME',
      'CLARITY',
      'ISO',
      'QUALITY',
      'SIZE',
      'FOCUS',
      'TIMER',
    ];
    push({
      title: 'Q MENU',
      panel: 'quick',
      full: true,
      configure: configureTiles,
      rows: () => {
        const tiles = camera.layers.flatMap((a, l) => (a.tile ? [layerRow(l)] : []));
        return [
          ...tiles,
          ...short
            .slice(0, Math.max(0, 16 - tiles.length))
            .map((label, i) => settingRow(ids[i], label)),
        ];
      },
    });
  }
  function action(item: RecipeItem) {
    if (typeof item === 'number') {
      choose(item);
      return true;
    }
    if (context() === 'recipe') {
      const r = stack.active(0);
      if (item === 'stack') {
        const next = new Set(hidden());
        if (next.has(r)) next.delete(r);
        else next.add(r);
        setHidden(next);
        refresh();
      } else if (item === 'auto') confirmAuto();
      else if (item === 'open') applyFavorite(r);
      else if (item === 'move') places(r);
      else if (item === 'control') membership(r);
      else if (item === 'save') {
        stack.commit(r);
        refresh();
      } else if (item === 'reset') {
        stack.reset(r);
        refresh();
      } else if (item === 'saveas')
        rename(r.name + ' 2', (name) => openRecipe(camera.copy(name, r)));
      else return false;
      return true;
    }
    if (context() === 'raw') {
      if (item === 'reset') raw();
      else if (item === 'open')
        push({
          title: 'LIBRARY PRESETS',
          rows: () =>
            stack.library.map((r) =>
              row(r.name, () => {
                stack.applyPreset(r);
                pop();
              }),
            ),
        });
      else return false;
      return true;
    }
    switch (item) {
      case 'save':
        drafts(true);
        break;
      case 'reset':
        drafts(false);
        break;
      case 'auto':
        confirmAuto();
        break;
      case 'quick':
        quick();
        break;
      case 'combined':
        copy();
        break;
      case 'stack':
        if (!stack.solo()) stack.layers.forEach((a) => (a.active = -1));
        stack.select(stack.target());
        overview();
        break;
      case 'control':
        controls();
        break;
      case 'move':
        showList('browse');
        break;
      case 'open':
        browseLibrary();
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
      context: context(),
      playback,
      panel: !!page() || !!list(),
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
        s.compare && context() === 'raw'
          ? { film: asShot.film, recipe: asShot.recipe, label: 'AS SHOT' }
          : s.compare && stack.active(l)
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
    focusRow(i, r);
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
    focusRow(i, r);
    r.turn(by);
    refresh();
  }
  function send(key: Input) {
    const s = state(),
      p = page(),
      k = naming();
    if (k) {
      if (key !== 'menu' && key !== 'layers' && key !== 'compare' && key !== 'fn1')
        type(press(k, key));
      return;
    }
    if (key === 'menu') {
      if (!p && !list()) shooting();
      else if (p) pop(true);
      else dismissList();
      return;
    }
    if (list() && !p) {
      if (key !== 'layers' && key !== 'compare' && key !== 'fn1') listKey(key);
      return;
    }
    if (key === 'layers' && (p?.screen === 'shooting' || p?.panel === 'quick')) {
      overview();
      return;
    }
    if (key === 'play' && p?.screen === 'shooting') {
      pop();
      playback();
      return;
    }
    if (p) {
      const selected = rows()[focus()];
      if (p.panel) {
        if (key === 'q' && p.screen === 'shooting') {
          quick();
          return;
        }
        if (key === 'fn1') {
          camera.use(0);
          refresh();
          return;
        }
        if (key === 'fn') {
          if (selected?.remove) selected.remove();
          else if (p.panel === 'quick' || !selected?.hold) p.configure?.();
          else selected.hold();
          return;
        }
        if (key === 'up' || key === 'down' || key === 'left' || key === 'right') {
          const i = focus();
          if (p.panel === 'quick') {
            const next = i + (key === 'up' ? -4 : key === 'down' ? 4 : key === 'left' ? -1 : 1);
            const vertical = key === 'up' || key === 'down';
            if (rows()[next] && (vertical || Math.floor(next / 4) === Math.floor(i / 4)))
              point(next);
            return;
          }
          if (p.panel === 'controls') {
            const firstRow = camera.layers.length;
            if (selected?.layer) {
              if (key === 'down') point(firstRow);
              else if (key === 'left' && i > 0) point(i - 1);
              else if (key === 'right' && i + 1 < firstRow) point(i + 1);
              return;
            }
            if (key === 'up' && i === firstRow) {
              const target = lastLayerId ?? selected?.owners?.at(-1)?.id;
              point(
                Math.max(
                  0,
                  camera.layers.findIndex((layer) => layer.id === target),
                ),
              );
              return;
            }
          }
        }
      }
      if (key === 'back' || key === 'q' || (key === 'left' && !selected?.turn)) pop(true);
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
    if (free && key === 'play') {
      playback();
      return;
    }
    if (free && key === 'fn1' && context() !== 'live') return;
    if (
      free &&
      key === 'back' &&
      !s.compare &&
      (s.focus.kind === 'rail' || (context() === 'recipe' && s.focus.kind === 'recipe'))
    ) {
      leaveEditor();
      return;
    }
    if (free && key === 'q' && !s.compare && context() !== 'live') {
      overview();
      return;
    }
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
    if (!hash) {
      shooting();
      return;
    }
    if (hash === '#shooting') shooting();
    else if (hash === '#seam') showList('browse', undefined, { l: 0, j: 6 });
    else if (hash === '#favorites') showList('browse');
    else if (hash === '#recipe') openRecipe(camera.library[0]);
    else if (hash === '#raw') raw();
    else if (hash === '#playback') playback();
    else if (hash === '#color') {
      newView();
      setState((s) => ({
        ...s,
        focus: { kind: 'setting', id: 'color' },
        collapsed: { ...s.collapsed, recipe: true, color: false },
        scrollTo: 'color',
      }));
    } else if (hash === '#compare') {
      editImage(stack.layers.length - 1, false);
      setWithout(true);
      setState((s) => ({ ...s, compare: { b: 'opened', split: 0.5 } }));
    } else if (hash === '#layers') overview();
    else if (hash === '#quick') quick();
    else if (hash === '#library') browseLibrary();
    else if (hash === '#pending') {
      camera.setValue(4, 2);
      shooting();
    } else if (hash === '#controls' || hash === '#controls-edit')
      controls(hash === '#controls-edit');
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
        camera = stack = createLayers(initial, true);
        refresh();
      }
      showExample(props.example ? '#' + props.example : location.hash);
    }),
  );
  const candidate = () => rows()[focus()]?.candidate;
  const picture = createMemo(() => {
    if (page()?.screen === 'playback') return asShot;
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
      <Show when={session()} keyed>
        {(_session) => (
          <UnifiedEditor
            s={picture()}
            set={(next) => {
              if (!page() && !list()) update(next);
            }}
            layers={view()}
          />
        )}
      </Show>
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
      <Show when={list()} keyed>
        {(config) => (
          <Organizer
            stack={camera}
            revision={state()}
            mode={config.mode}
            start={config.start}
            connect={(send) => (listKey = send)}
            close={dismissList}
            remove={removeRow}
            library={browseLibrary}
            open={openRow}
            add={append}
            changed={refresh}
            before={() => rootActions()}
            after={() => rootActions(true)}
          />
        )}
      </Show>
      <Show when={page()}>
        <div class={page()?.full ? 'layer-panel layer-full' : 'layer-panel'}>
          <Show
            when={page()?.panel}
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

                  { cap: 'back', label: 'BACK' },
                ]}
                send={(k) => {
                  if (k === 'ok' || k === 'back' || k === 'fn') send(k);
                }}
              />
            }
          >
            {(kind) => (
              <ShootingPanel
                kind={kind()}
                title={page()!.title}
                rows={rows()}
                focus={focus()}
                auto={state().recipeAutoUpdate}
                editing={page()?.editing?.() ?? false}
                send={send}
                tap={tap}
                turn={turn}
                configure={() => page()?.configure?.()}
              />
            )}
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
          { key: 'menu', label: 'MENU' },
          { key: 'layers', label: 'LAYERS' },
          { key: 'compare', label: 'A|B' },
          { key: 'fn1', label: 'Fn1' },
        ]}
      />
    </div>
  );
}
