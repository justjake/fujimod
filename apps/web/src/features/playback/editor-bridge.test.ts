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
  customQuestion,
  frameActions,
  initialFilmCatalog,
  isRecipeDirty,
  sectionOfFocus,
  settingsIn,
  type EditVersion,
  type UnifiedState,
} from './editor/model';
import { isFullFrame } from './editor/crop';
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
  expect(FRAME_GRID.flat()).toEqual(['strip', 'version', 'reflect', 2, 3, 4, 1, 5]);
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

test('FRONT moves from THIS FRAME to CROP, where ▶ picks a shape', () => {
  const onCrop = press(opened(), 'fr').state;
  expect(sectionOfFocus(onCrop.focus)).toBe('crop');
  const free = press(onCrop, 'right').state;
  expect(free.shotCrop?.aspect).toBe('free');
  const cropped = press(free, 'right').state;
  expect(cropped.shotCrop?.aspect).toBe('17:6');
  expect(cropped.shotCrop && isFullFrame(cropped.shotCrop)).toBe(false);
});

/** OK on the frame's row, then the action labeled `label`. */
function frameAction(s: UnifiedState, label: string) {
  const open = press({ ...s, focus: { kind: 'raw', item: 'strip' } }, 'ok').state;
  expect(open.picker?.kind).toBe('frame-actions');
  const at = frameActions(open).findIndex((row) => row.label.startsWith(label));
  expect(at).toBeGreaterThanOrEqual(0);
  return press({ ...open, picker: { kind: 'frame-actions', at } }, 'ok');
}

test('the frame’s actions undo and redo changes, versions included', () => {
  const s = opened();
  expect(frameActions(s).map((r) => [r.label, r.detail, r.dim])).toEqual([
    ['UNDO', undefined, true],
    ['REDO', undefined, true],
    ['BACK TO AS SHOT', undefined, true],
    ['COPY EDIT TO GROUP', '1 FRAME', false],
  ]);
  const edited = withFilm(s, 'acros');
  const undone = frameAction(edited, 'UNDO').state;
  expect(undone.versions).toHaveLength(1);
  expect(undone.activeVersion).toBe(0);
  expect(undone.filmId).toBe(s.filmId);
  const redone = frameAction(undone, 'REDO').state;
  expect(redone.versions).toHaveLength(2);
  expect(redone.filmId).toBe('acros');
});

test('EDIT FROM takes a saved version’s look; COPY EDIT TO GROUP hands the group to playback', () => {
  const two = withFilm(
    press({ ...withFilm(opened(), 'acros'), focus: { kind: 'raw', item: 'version' } }, 'ok').state,
    'velvia',
  );
  expect(two.activeVersion).toBe(2);
  const from = frameAction(two, 'EDIT FROM 1').state;
  expect(from.filmId).toBe('acros');
  expect(from.activeVersion).toBe(2);

  const copied = frameAction(two, 'COPY EDIT TO GROUP');
  expect(copied.createBatch?.label).toBe('GROUP');
  expect(copied.createBatch?.frames.map((f) => f.photoNo)).toEqual([card.photos[1].no]);
  expect(copied.state.copyToGroup).toBeUndefined();
});

test('+ NEW starts the next numbered version; Q compares instead of leaving', () => {
  const s = withFilm(opened(), 'acros');
  /* OK on the variants row is + NEW VARIANT. */
  const next = press({ ...s, focus: { kind: 'raw', item: 'version' } }, 'ok').state;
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
  const asked = ok(onRecipe({ ...start, recipe: { ...start.recipe, exposure: 5 } }, 'C2'));
  expect(asked.ask).toEqual({ kind: 'apply', slot: 'C2', at: 1 });
  expect(customQuestion(asked, asked.ask!).title).toBe('APPLY C2?');
  /* BACK gives the safe answer: nothing changes. */
  expect(dispatchEditorKey(asked, 'back', DEFAULT_EDITOR_AUX).state.versions).toHaveLength(1);
  const next = ok({ ...asked, ask: { ...asked.ask!, at: 0 } });
  expect(next.ask).toBeNull();
  expect(next.versions).toHaveLength(2);
  expect(next.recipeName).toBe(slot.name);
  expect(next.recipe).toEqual({ ...slot.recipe, exposure: 5 });
});

test('copying another frame takes its look and enables COPY FROM', () => {
  const start = opened();
  /* The other frames: not the one being edited. */
  expect(start.copySources?.length).toBe(
    card.photos.filter((p) => p.type !== 'movie' && !p.erased).length - 1,
  );
  expect(start.copySources?.some((c) => c.name === start.frame?.name)).toBe(false);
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
  const asking = ok({ ...picking, picker: { kind: 'save-to', at: 4 } });
  expect(asking.ask).toEqual({ kind: 'save', slot: 'C5', at: 1 });
  expect(customQuestion(asking, asking.ask!).title).toBe('SAVE TO C5?');
  const saved = dispatchEditorKey(
    { ...asking, ask: { ...asking.ask!, at: 0 } },
    'ok',
    DEFAULT_EDITOR_AUX,
  );
  expect(saved.syncedSlot?.slot).toBe('C5');
  expect(saved.state.savedSlot).toBeUndefined();
  const entry = saved.state.savedRecipes?.find((r) => r.slot === 'C5');
  expect(entry?.recipe).toEqual(start.recipe);
  expect(entry?.filmId).toBe(start.filmId);
});
