import {
  cloneFilm,
  NEUTRAL_RECIPE,
  type UnifiedState,
  type Film,
} from '../../../features/playback/editor/model';
import { fields, ids, toIndex, fromIndex, type LayerRecipe as Recipe } from './layer-settings';

type Layer = {
  id: number;
  name?: string;
  links: Record<number, number>;
  slots: Recipe[];
  active: number;
  tile: boolean;
};
type Source =
  | { kind: 'recipe'; recipe: Recipe; code: string; hidden?: () => boolean; slots?: () => string[] }
  | { kind: 'raw'; layers: Layer[]; library: Recipe[] };
export function createLayers(initial: UnifiedState, fresh = false, source?: Source) {
  const colors = ['#bb96ff', '#64e2c3', '#ffc071', '#ff90b6', '#87bcff', '#d3e97a'];
  const films = [...initial.films];
  const schema = fields(films);
  const labels = schema.map((s) => s.label);
  const options = schema.map((s) => s.values);
  const defaults = schema.map((s) => s.initial);
  const manual = [...defaults];
  function recipe(name: string, changes: Record<number, number>): Recipe {
    const values = [...defaults];
    for (const [i, v] of Object.entries(changes)) values[+i] = v;
    return { draft: new Map(), name, values, included: new Set(Object.keys(changes).map(Number)) };
  }
  const base = ['Chrome', 'Provia', 'Velvia', 'Soft light', 'Mono', 'Cinema', 'Portrait'].map(
    (name, i) =>
      recipe(name, {
        0: [3, 0, 1, 2, 6, 7, 4][i],
        1: 0,
        2: 1,
        3: 3,
        4: i ? 3 : 1,
        5: 2,
        6: 4,
        7: 2,
      }),
  );
  const light = [
    recipe('Golden hour', {
      1: 3,
      2: 0,
      4: 3,
      [ids.indexOf('shiftR')]: 11,
      [ids.indexOf('shiftB')]: 6,
    }),
    recipe('Overcast', { 1: 4, 3: 1 }),
    recipe('Neon', { 1: 8, 4: 4 }),
  ];
  const finish = [
    recipe('Punch', { 3: 4, 4: 4 }),
    recipe('Muted', { 4: 0, 5: 1 }),
    recipe('Grain', { 8: 2 }),
  ];
  const library = [
    recipe('Soft fade', { 2: 0, 3: 1, 4: 1, 8: 1 }),
    recipe('Blue hour', { 1: 3, 4: 3 }),
    ...base,
    ...light,
    ...finish,
  ];

  const layers: Layer[] = (fresh ? [base] : [base, light, finish]).map((slots, id) => ({
    id,
    links: {},
    slots,
    active: 0,
    name: ['BASE', 'LIGHT', 'FINISH'][id],
    tile: true,
  }));
  if (source?.kind === 'recipe') {
    layers.splice(1);
    layers[0].slots = [source.recipe];
    layers[0].name = source.recipe.name;
  }
  if (source?.kind === 'raw') {
    // A playback preset is a detached working copy. Developing the frame
    // never changes a camera recipe, its pending edits or its active slot.
    const isolated = structuredClone(source);
    layers.splice(0, layers.length, ...isolated.layers);
    library.splice(0, library.length, ...isolated.library);
    layers.forEach((a) => (a.active = -1));
    ids.forEach((id, i) => {
      if (id in initial.recipe) manual[i] = toIndex(id, initial.recipe[id]);
    });
    manual[0] = films.findIndex((f) => f.id === initial.filmId);
  }
  const positions = ['Fn1', 'A', 'B', 'C', '1', '2', 'Fn2', 'Fn3', 'Fn4', 'D', 'E', '3'];
  const banks = [
    { name: 'Shortcut button', keys: [0, 6, 7, 8] },
    { name: 'Dial', keys: [1, 2, 3, 9, 10] },
    { name: 'Switch', keys: [4, 5, 11] },
  ];
  const assigned = (n: number) => layers.findIndex((a) => n in a.links);
  const controlName = (n: number) =>
    positions[n].startsWith('Fn')
      ? positions[n]
      : banks.find((b) => b.keys.includes(n))!.name + ' ' + positions[n];
  if (!fresh && !source) {
    layers[2].links = { 0: -2, 4: -1, 5: 0 };
    layers[1].links = { 1: 0, 2: 1, 3: 2 };
  }
  function remap(a: Layer, index: (j: number) => number) {
    for (const [key, j] of Object.entries(a.links)) if (j >= 0) a.links[+key] = index(j);
  }
  const tint = (l: number) =>
    l < 0 ? '#dedfe3' : (colors[l] ?? 'hsl(' + ((l * 137) % 360) + ' 75% 75%)');
  const color = (l: number) => tint(layers[l]?.id ?? l);
  const code = (l: number, s = layers[l].active) =>
    source?.kind === 'recipe' ? source.code : s < 0 ? 'OFF' : 'C' + (10 * l + s + 1);
  const active = (l: number) => layers[l].slots[layers[l].active];
  function save(r: Recipe, i: number, j: number) {
    if (r.protected) return;
    if (i === 0) {
      r.film = r.draft.get(0) === j ? r.filmDraft : r.values[0] === j ? r.film : undefined;
      r.filmDraft = undefined;
    }

    r.values[i] = j;
    r.draft.delete(i);
    r.included.add(i);
  }
  function moveSlot(source: number, index: number, target: number, at: number) {
    // Track assignments by slot, even when two slots reference the same recipe.
    const rows = layers.map((a) =>
      a.slots.map((recipe, j) => ({
        recipe,
        active: a.active === j,
        keys: Object.keys(a.links)
          .map(Number)
          .filter((k) => a.links[k] === j),
      })),
    );
    const moving = rows[source][index];
    if (source !== target && rows[target].length === 10) {
      rows[source][index] = rows[target][at];
      rows[target][at] = moving;
    } else {
      rows[source].splice(index, 1);
      rows[target].splice(at, 0, moving);
    }
    layers.forEach((a, l) => {
      if (l !== source && l !== target) return;
      for (const key of Object.keys(a.links).map(Number))
        if (a.links[key] >= 0) delete a.links[key];
      a.slots = rows[l].map((s) => s.recipe);
      a.active = rows[l].findIndex((s) => s.active);
      if (l === target && moving.active) a.active = at;
      rows[l].forEach((s, j) => s.keys.forEach((key) => (a.links[key] = j)));
    });
  }
  let nextId = layers.length;
  let focusId = layers[0].id;
  let isolated = source?.kind === 'recipe';
  let auto = false;
  const global = new Set<number>();
  let manualFilm: Film | undefined = source?.kind === 'raw' ? initial.film : undefined;
  const target = () => layers.findIndex((a) => a.id === focusId);
  const name = (l: number) => layers[l].name?.trim() || 'LAYER ' + (l + 1);
  function select(l: number, solo = false) {
    focusId = layers[l].id;
    isolated = solo && !!active(l);
  }
  function activate(l: number, j: number) {
    layers[l].active = j;
    select(l, isolated && l === target());
  }
  function step(l: number, by: number) {
    const a = layers[l],
      n = a.slots.length + 1;
    activate(l, ((a.active + 1 + by + n) % n) - 1);
  }
  function use(n: number) {
    const l = assigned(n);
    if (l < 0) return;
    const j = layers[l].links[n];
    if (j === -2) step(l, 1);
    else activate(l, j);
  }
  function bind(n: number, l?: number, j = -1) {
    for (const a of layers) delete a.links[n];
    if (l !== undefined) layers[l].links[n] = j;
  }
  function insert(l: number, at: number, r: Recipe, newLayer = false) {
    if (newLayer)
      layers.splice(l, 0, { id: nextId++, active: -1, slots: [], links: {}, tile: true });
    const a = layers[l];
    if (a.slots.length >= 10) return;
    a.slots.splice(at, 0, r);
    if (a.active >= at) a.active++;
    if (a.slots.length === 1) a.active = 0;
    remap(a, (j) => (j >= at ? j + 1 : j));
    if (!library.includes(r)) library.push(r);
  }
  function remove(l: number, j: number) {
    const a = layers[l];
    a.slots.splice(j, 1);
    if (a.active === j) a.active = -1;
    else if (a.active > j) a.active--;
    for (const k of Object.keys(a.links).map(Number)) if (a.links[k] === j) delete a.links[k];
    remap(a, (v) => (v > j ? v - 1 : v));
    if (!active(target())) isolated = false;
  }
  function removeLayer(l: number) {
    if (l <= 0) return;
    if (target() === l) select(0);
    layers.splice(l, 1);
  }
  function moveLayer(l: number, to: number) {
    if (l > 0 && to > 0 && to < layers.length) layers.splice(to, 0, layers.splice(l, 1)[0]);
  }
  function checkpoint() {
    const before = structuredClone({ layers, library, focusId, isolated, banks });
    return () => {
      layers.splice(0, layers.length, ...before.layers);
      library.splice(0, library.length, ...before.library);
      focusId = before.focusId;
      isolated = before.isolated;
      banks.splice(0, banks.length, ...before.banks);
    };
  }
  const owners = (i: number, all = false, read = active) =>
    layers.flatMap((a, l) =>
      !global.has(i) && (all || !isolated || l === target()) && read(l)?.included.has(i) ? [l] : [],
    );
  const current = (i: number, l = owners(i).at(-1)) =>
    l === undefined ? manual[i] : (active(l).draft.get(i) ?? active(l).values[i]);
  const value = (i: number, l = owners(i).at(-1)) => options[i][current(i, l)];
  function assignments(r: Recipe) {
    return layers.flatMap((a, l) =>
      a.slots.flatMap((recipe, j) =>
        recipe === r ? [{ l, j, ...mark(l, j), active: a.active === j }] : [],
      ),
    );
  }
  function contributors(i: number) {
    return owners(i).map((l) => ({ ...mark(l), dirty: active(l).draft.has(i) }));
  }
  function setValue(i: number, v: number) {
    const l = owners(i).at(-1);
    if (l === undefined) {
      manual[i] = v;
      if (i === 0) manualFilm = undefined;
    } else change(active(l), i, v);
  }
  function revert(i: number) {
    const l = owners(i).at(-1);
    if (l === undefined) return;
    const r = active(l);
    r.draft.delete(i);
    if (i === 0) r.filmDraft = undefined;
  }
  function setAuto(on: boolean) {
    if (on)
      for (const r of source?.kind === 'recipe' ? [source.recipe] : library)
        if (!r.protected) commit(r);
    auto = on;
  }
  function mark(l: number, j = layers[l].active) {
    const r = layers[l].slots[j];
    return {
      id: layers[l].id,
      name: name(l),
      recipe: r?.name,
      code: code(l, j),
      color: color(l),
      dirty: !!r?.draft.size,
    };
  }
  function compose(
    mode: 'live' | 'all' | 'without' | 'saved' = 'live',
    candidate?: { layer: number; slot: number },
  ) {
    // Browsing a slot changes only the preview. Higher layers still win.
    const index = (l: number) => (candidate?.layer === l ? candidate.slot : layers[l].active);
    const read = (l: number) => layers[l].slots[index(l)];
    const saved = mode === 'saved';
    const recipe = { ...NEUTRAL_RECIPE };
    let filmId = films[manual[0]].id,
      film = manualFilm ?? films[manual[0]].film;
    const rows: Record<string, ReturnType<typeof mark>[]> = {};
    const values = ids.map((id, i) => {
      const list = owners(i, mode === 'all' || mode === 'without', read).filter(
        (l) => mode !== 'without' || l !== target(),
      );
      rows[id] = list.map((l) => ({ ...mark(l, index(l)), dirty: read(l).draft.has(i) }));
      const last = list.at(-1),
        r = last === undefined ? undefined : read(last);
      const v = r ? (saved ? r.values[i] : (r.draft.get(i) ?? r.values[i])) : manual[i];
      if (i === 0 && r) {
        filmId = films[v].id;
        film = (!saved ? r.filmDraft : undefined) ?? r.film ?? films[v].film;
      } else if (id in recipe) recipe[id] = fromIndex(id, v);
      return v;
    });
    return { rows, film, filmId, recipe, values };
  }
  // Audition an unassigned Library recipe over the image without changing any slot.
  function preview(s: UnifiedState, r: Recipe): UnifiedState {
    const recipe = { ...s.recipe };
    let { film, filmId } = s;
    for (const i of r.included) {
      const v = r.draft.get(i) ?? r.values[i],
        id = ids[i];
      if (i === 0) {
        film = r.filmDraft ?? r.film ?? films[v].film;
        filmId = films[v].id;
      } else if (id in recipe) recipe[id] = fromIndex(id, v);
    }
    return { ...s, recipe, film, filmId, filmOnly: false, compare: null };
  }
  function applyPreset(r: Recipe) {
    if (source?.kind !== 'raw') return;
    layers.forEach((a) => (a.active = -1));
    const result = preview(initial, r);
    ids.forEach((id, i) => {
      if (id in result.recipe) manual[i] = toIndex(id, result.recipe[id]);
    });
    manual[0] = films.findIndex((f) => f.id === result.filmId);
    manualFilm = result.film;
    preset = r.name;
  }
  let preset = '';
  function project(s: UnifiedState): UnifiedState {
    if (!active(target())) isolated = false;
    const live = compose(),
      saved = compose('saved'),
      r = active(target());
    return {
      ...s,
      layerRows:
        source?.kind === 'recipe'
          ? [
              {
                item: 'name',
                label:
                  source.code + '  ' + source.recipe.name + (source.recipe.draft.size ? ' •' : ''),
              },
              { item: 'move', label: 'ADD TO FAVORITES' },
              ...(source.slots?.().length
                ? [{ item: 'open' as const, label: 'APPLY ' + source.slots().join(' · ') }]
                : []),
              { item: 'control', label: 'INCLUDED SETTINGS' },
              { item: 'stack', label: source.hidden?.() ? 'MOVE TO LIBRARY' : 'MOVE TO HIDDEN' },
              { item: 'save', label: 'SAVE CHANGES' },
              { item: 'reset', label: 'RESET CHANGES' },
              { item: 'saveas', label: 'SAVE AS NEW' },
              { item: 'author', label: 'AUTHOR' },
              {
                item: 'protect',
                label: source.recipe.protected ? 'PROTECT · ON' : 'PROTECT · OFF',
              },
              { item: 'auto', label: 'AUTO UPDATE' },
              { item: 'share', label: 'SHOW QR CODE' },
            ]
          : source?.kind === 'raw'
            ? [
                { item: 'reset', label: 'AS SHOT' },
                ...layers.map((_, item) => ({ item, label: name(item) })),
                { item: 'open', label: preset ? 'PRESET · ' + preset : 'LIBRARY PRESETS' },
              ]
            : [
                ...(isolated ? [{ item: 'stack' as const, label: 'SHOW STACK' }] : []),
                ...layers.map((_, item) => ({ item, label: name(item) })),
                { item: 'move', label: 'EDIT/SAVE CUSTOM SETTING' },
                { item: 'open', label: 'LIBRARY' },
                { item: 'control', label: 'CONTROLS' },
                { item: 'quick', label: 'Q MENU' },
                { item: 'auto', label: 'AUTO UPDATE' },
                { item: 'save', label: 'SAVE CHANGES' },
                { item: 'reset', label: 'RESET CHANGES' },
                { item: 'combined', label: 'SAVE COMBINED AS NEW' },
                ...(!isolated && layers.some((a) => a.active >= 0)
                  ? [{ item: 'stack' as const, label: 'TURN ALL LAYERS OFF' }]
                  : []),
              ],
      recipe: live.recipe,
      savedRecipe: saved.recipe,
      slot: r ? code(target()) : '',
      recipeName: r?.name ?? 'OFF',
      recipeAuthor: r?.author ?? '',
      recipeProtected: !!r?.protected,
      recipeAutoUpdate: auto,
      film: live.film,
      filmId: live.filmId,
      savedFilmId: saved.filmId,
    };
  }
  function saveSetting(r: Recipe, i: number) {
    if (r.protected) return;
    include(r, i, true);
  }
  function commit(r: Recipe) {
    if (r.protected) return;
    r.draft.forEach((v, i) => (r.values[i] = v));
    if (r.filmDraft) r.film = r.filmDraft;
    reset(r);
  }
  function reset(r: Recipe) {
    r.draft.clear();
    r.filmDraft = undefined;
  }
  function include(r: Recipe, i: number, on: boolean) {
    if (r.protected) return;
    if (on) {
      const source = compose();
      save(r, i, source.values[i]);
      if (i === 0) r.film = cloneFilm(source.film);
    } else {
      r.included.delete(i);
      r.draft.delete(i);
      if (i === 0) r.filmDraft = undefined;
    }
  }
  function change(r: Recipe, i: number, v: number, film?: Film) {
    if (r.protected) return;
    r.included.add(i);
    if (auto) {
      save(r, i, v);
      if (film) r.film = cloneFilm(film);
      return;
    }
    if (
      r.values[i] === v &&
      (!film || JSON.stringify(film) === JSON.stringify(r.film ?? films[v].film))
    ) {
      r.draft.delete(i);
      if (i === 0) r.filmDraft = undefined;
    } else {
      r.draft.set(i, v);
      if (i === 0) r.filmDraft = cloneFilm(film ?? films[v].film);
    }
  }
  function update(prev: UnifiedState, s: UnifiedState) {
    const r = active(target());
    if (r) {
      if (!r.protected) {
        r.name = s.recipeName;
        r.author = s.recipeAuthor;
      }
      r.protected = s.recipeProtected;
    }
    if (auto !== s.recipeAutoUpdate) setAuto(s.recipeAutoUpdate);
    let changed = false;
    function apply(i: number, v: number, film?: Film) {
      const l = isolated ? target() : owners(i).at(-1);
      if (l === undefined) {
        manual[i] = v;
        if (film) manualFilm = film;
      } else {
        change(active(l), i, v, film);
        if (!isolated) select(l);
      }
      changed = true;
    }
    ids.forEach((id, i) => {
      if (s.recipe[id] !== prev.recipe[id]) apply(i, toIndex(id, s.recipe[id]));
    });
    if (prev.filmId !== s.filmId || prev.film !== s.film || prev.films !== s.films) {
      films.splice(0, films.length, ...s.films);
      options[0] = films.map((f) => f.short);
      const index = films.findIndex((f) => f.id === s.filmId);
      if (index >= 0) apply(0, index, s.film);
    }
    return changed ||
      (source?.kind === 'recipe' &&
        (prev.recipeName !== s.recipeName || prev.recipeProtected !== s.recipeProtected))
      ? project(s)
      : s;
  }
  function copy(title: string, source?: Recipe) {
    const r = recipe(title, {});
    const all = compose('all');
    r.included = new Set(source?.included ?? ids.map((_, i) => i));
    r.values = source ? source.values.map((v, i) => source.draft.get(i) ?? v) : all.values;
    if (r.included.has(0))
      r.film = cloneFilm(
        source ? (source.filmDraft ?? source.film ?? films[r.values[0]].film) : all.film,
      );
    library.unshift(r);
    return r;
  }
  return {
    layers,
    setGlobal: (i: number, on: boolean) => {
      if (on) {
        manual[i] = current(i);
        if (i === 0) manualFilm = cloneFilm(compose().film);
        global.add(i);
      } else global.delete(i);
    },
    library,
    banks,
    controlName,
    assigned,
    bind,
    use,
    labels,
    options,
    active,
    name,
    code,
    color,
    mark,
    assignments,
    contributors,
    setValue,
    revert,
    setAuto,
    owners,
    current,
    value,
    compose,
    preview,
    applyPreset,
    project,
    update,
    step,
    activate,
    select,
    target,
    solo: () => isolated,
    change,
    saveSetting,
    commit,
    reset,
    include,
    recipe,
    insert,
    remove,
    removeLayer,
    moveLayer,
    moveSlot,
    checkpoint,
    copy,
  };
}
