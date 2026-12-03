import { expect, test } from 'vite-plus/test';

import {
  DEFAULT_EDITOR_AUX,
  buildEditorStateFromPlayback,
  dispatchEditorKey,
  syncVersionAfterEdit,
} from './editor-bridge';
import { cloneFilm, type UnifiedState } from './editor/model';
import { buildSampleCard } from './sample-card';

const card = buildSampleCard();
const opened = () =>
  buildEditorStateFromPlayback(
    { photos: card.photos.slice(0, 2), activeIndex: 0, group: null },
    card.liveSlots,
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
