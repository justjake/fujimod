import assert from 'node:assert/strict';
import { test } from 'vite-plus/test';
import { cut } from '../src/home/reel-direction.ts';
import type { ReelCue } from '../src/home/feature-media.ts';

function recording(...cues: ReelCue[]) {
  return { video: 'walkthrough.mp4', still: 'frame.webp', cues };
}

test('the panoramic shot ends before the next menu, regardless of chapter order', () => {
  const aspect = { text: 'ASPECT RATIO', start: 1, end: 4.2 };
  assert.deepEqual(
    cut('shooting', recording(aspect, { text: 'IMAGE QUALITY', start: 4.2, end: 7 })),
    { ...aspect, rate: 0.5 },
  );
});

test('the dial shot includes the assignment and gives each ISO value a second', () => {
  for (const offset of [0, 4.4]) {
    const dial = 6.2 + offset;
    const clip = cut(
      'controls',
      recording(
        { text: 'UNLOCKED CONTROLS', start: offset, end: dial },
        { text: 'EV DIAL', start: dial, end: dial + 2.9 },
        { text: 'CHECK FOR UPDATES', start: dial + 2.9, end: dial + 4 },
      ),
    );
    assert.ok(clip);
    assert.equal(clip.start, dial - 1.3);
    assert.equal(clip.end, dial + 2.9);
    assert.equal(0.4 / clip.rate, 1);
  }
});

test('the library skips the long scroll and the shutter wait, and requires both chapters', () => {
  const library = { text: 'LIBRARY', start: 0, end: 3.9 };
  const glow = { text: 'HALATION', start: 3.9, end: 9.6 };
  assert.deepEqual(cut('looks', recording(library, glow)), { start: 1, end: 7.1, rate: 0.55 });
  assert.equal(cut('looks', recording(library)), undefined);
  assert.equal(cut('looks', recording(library, { ...glow, end: 4 })), undefined);
});
