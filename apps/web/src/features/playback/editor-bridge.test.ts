import { expect, test } from 'vite-plus/test';

import {
  DEFAULT_EDITOR_AUX,
  buildEditorStateFromPlayback,
  dispatchEditorKey,
  nextVersionNumber,
  syncVersionAfterEdit,
  uniqueLookLabel,
  versionNumber,
} from './editor-bridge';
import {
  BASE_RECIPE,
  EXPOSURE_ZERO,
  FRAME_GRID,
  cloneFilm,
  initialFilmCatalog,
  isRecipeDirty,
  settingsIn,
  type EditVersion,
  type UnifiedState,
} from './editor/model';
import { buildSampleCard, fno } from './sample-card';

const card = buildSampleCard();
const opened = () =>
  buildEditorStateFromPlayback(
    { photos: card.photos.slice(0, 2), activeIndex: 0, group: null },
    card.liveSlots,
    card.photos,
  );

/** An edit: the frame's film changed to `id`. */
function withFilm(s: UnifiedState, id: string): UnifiedState {
  const entry = s.films.find((f) => f.id === id);
  if (!entry) throw new Error(`no film ${id}`);
  return syncVersionAfterEdit(s, { ...s, filmId: entry.id, film: cloneFilm(entry.film) });
}

const press = (s: UnifiedState, k: Parameters<typeof dispatchEditorKey>[1]) =>
  dispatchEditorKey(s, k, DEFAULT_EDITOR_AUX);

test('the editor opens on THIS FRAME, with CROP open and EXPOSURE leading LIGHT', () => {
  const s = opened();
  expect(s.frame?.name).toBe(fno(card.photos[0]));
  expect(s.rawFrames).toHaveLength(1);
  expect(s.focus).toEqual({ kind: 'raw', item: 'strip' });
  expect(s.collapsed.raw).toBe(false);
  expect(s.collapsed.crop).toBe(false);
  expect(FRAME_GRID.flat()).toEqual(['strip', 'version', 'newVersion', 'reflect', 2, 3, 4, 1, 5]);
  expect(settingsIn('light', true)[0].id).toBe('exposure');
  expect(s.recipe.exposure).toBe(EXPOSURE_ZERO);
  expect(isRecipeDirty(s)).toBe(false);
  expect(s.slot).toBe('');
});

test('EXPOSURE is the version’s push or pull, and REVERT TO AS SHOT undoes it', () => {
  const s = opened();
  const pushed = syncVersionAfterEdit(s, {
    ...s,
    recipe: { ...s.recipe, exposure: EXPOSURE_ZERO + 3 },
  });
  expect(pushed.versions).toHaveLength(2);
  expect(pushed.activeVersion).toBe(1);
  expect(pushed.versions?.[1].recipe.exposure).toBe(EXPOSURE_ZERO + 3);

  const reverted = press({ ...pushed, focus: { kind: 'raw', item: 'reflect' } }, 'ok').state;
  expect(reverted.activeVersion).toBe(1);
  expect(reverted.recipe).toEqual(s.recipe);
  expect(reverted.versions?.[1].recipe.exposure).toBe(EXPOSURE_ZERO);
});

test('+ NEW starts the next numbered version; Q compares instead of leaving', () => {
  const s = withFilm(opened(), 'acros');
  const next = press({ ...s, focus: { kind: 'raw', item: 'newVersion' } }, 'ok').state;
  expect(next.versions).toHaveLength(3);
  expect(next.activeVersion).toBe(2);

  const q = press(s, 'q');
  expect(q.exit).toBeFalsy();
  expect(q.state.compare).toBeTruthy();
  expect(press(s, 'play').exit).toBe(true);
});

const film = initialFilmCatalog()[0].film;
const version = (label: string, nextNumber?: number): EditVersion => ({
  id: label,
  label,
  filmId: 'classic-chrome',
  film: cloneFilm(film),
  recipeName: 'R',
  slot: 'C1',
  recipe: { ...BASE_RECIPE },
  filmOnly: false,
  nextNumber,
});

test('new variants take one above the highest number the photo ever issued', () => {
  const orig = version('ORIG');
  expect(uniqueLookLabel('classic-chrome', [orig])).toBe('1 CC');
  expect(uniqueLookLabel('astia', [orig, version('1 CC'), version('2 PNH')])).toBe('3 AST');
  /* Erasing the highest variant does not free its number. */
  expect(nextVersionNumber([version('ORIG', 4), version('1 CC')])).toBe(4);
});

test('a film change keeps the variant’s number', () => {
  const versions = [version('ORIG'), version('1 CC'), version('2 AST')];
  expect(uniqueLookLabel('acros', versions, undefined, 1)).toBe('1 ACROS');
  expect(versionNumber('ORIG')).toBeUndefined();
});

const onRecipe = (
  s: UnifiedState,
  item: 'C2' | 'saveto' | 'copyframe' | 'copylast',
): UnifiedState => ({
  ...s,
  collapsed: { ...s.collapsed, recipe: false },
  focus: { kind: 'recipe', item },
});
const ok = (s: UnifiedState) => dispatchEditorKey(s, 'ok', DEFAULT_EDITOR_AUX).state;

test('a custom setting applied to the shot makes a variant that keeps its exposure', () => {
  const start = opened();
  const slot = start.savedRecipes?.find((r) => r.slot === 'C2');
  if (!slot) throw new Error('no C2');
  const next = ok(onRecipe({ ...start, recipe: { ...start.recipe, exposure: 5 } }, 'C2'));
  expect(next.versions).toHaveLength(2);
  expect(next.recipeName).toBe(slot.name);
  expect(next.recipe).toEqual({ ...slot.recipe, exposure: 5 });
});

test('copying another frame takes its look and enables COPY FROM', () => {
  const start = opened();
  expect(start.copySources?.length).toBe(card.photos.filter((p) => p.type !== 'movie').length);
  const picking = ok(onRecipe(start, 'copyframe'));
  expect(picking.picker).toEqual({ kind: 'copy-frame', at: 0 });
  const target = start.copySources?.[1];
  if (!target) throw new Error('no source');
  const copied = ok({ ...picking, picker: { kind: 'copy-frame', at: 1 } });
  expect(copied.copiedFrom).toBe(1);
  expect(copied.filmId).toBe(target.filmId);
  expect(copied.versions?.length).toBeGreaterThan(1);
  const again = ok(onRecipe({ ...copied, filmId: 'acros' }, 'copylast'));
  expect(again.filmId).toBe(target.filmId);
});

test('saving into a custom setting stores the look and reports the slot', () => {
  const start = opened();
  const picking = ok(onRecipe(start, 'saveto'));
  expect(picking.picker?.kind).toBe('save-to');
  const saved = dispatchEditorKey(
    { ...picking, picker: { kind: 'save-to', at: 4 } },
    'ok',
    DEFAULT_EDITOR_AUX,
  );
  expect(saved.syncedSlot?.slot).toBe('C5');
  expect(saved.state.savedSlot).toBeUndefined();
  const entry = saved.state.savedRecipes?.find((r) => r.slot === 'C5');
  expect(entry?.recipe).toEqual(start.recipe);
  expect(entry?.filmId).toBe(start.filmId);
});
