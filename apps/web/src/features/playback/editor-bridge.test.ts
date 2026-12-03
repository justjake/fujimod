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
  cloneFilm,
  initialFilmCatalog,
  type EditVersion,
  type UnifiedState,
} from './editor/model';
import { buildSampleCard } from './sample-card';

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

const frontDial = (s: UnifiedState, k: 'fl' | 'fr') =>
  dispatchEditorKey(s, k, DEFAULT_EDITOR_AUX).state;

test('switching frames in the editor keeps each frame’s own variants', () => {
  const first = withFilm(opened(), 'acros');
  expect(first.versions).toHaveLength(2);

  /* The next frame shows its own original, not the first frame's edit. */
  const second = frontDial(first, 'fr');
  expect(second.crop).toBe(2);
  expect(second.versions).toHaveLength(1);
  expect(second.filmId).toBe(second.rawFrames?.[1].versions?.[0].filmId);

  /* An edit there lands on the second frame only. */
  const editedSecond = withFilm(second, 'velvia');
  expect(editedSecond.rawFrames?.[1].versions?.map((v) => v.filmId)).toContain('velvia');
  expect(editedSecond.rawFrames?.[0].versions?.map((v) => v.filmId)).not.toContain('velvia');
  expect(editedSecond.rawFrames?.[0].edited).toBe(true);
  expect(editedSecond.rawFrames?.[1].edited).toBe(true);

  /* Back on the first frame, its own edit is shown again. */
  const back = frontDial(editedSecond, 'fl');
  expect(back.crop).toBe(1);
  expect(back.filmId).toBe('acros');
  expect(back.versions).toHaveLength(2);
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
