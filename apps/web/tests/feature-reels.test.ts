import assert from 'node:assert/strict';
import { test } from 'vite-plus/test';
import { cut } from '../src/home/reel-direction.ts';
import type { ReelCue } from '../src/home/feature-media.ts';

function recording(...cues: ReelCue[]) {
  return { video: 'walkthrough.mp4', still: 'frame.webp', cues };
}

test('the panoramic shot ends before the next menu, regardless of chapter order', () => {
  const aspect = { text: 'ASPECT RATIO', start: 1, end: 4.2 };
  const clip = cut('shooting', recording(aspect, { text: 'PHOTOMETRY', start: 4.2, end: 7 }));
  assert.ok(clip);
  assert.equal(clip.start, aspect.start);
  assert.equal(clip.end, aspect.end);
  assert.equal(clip.title(clip.start), '65:24 panorama');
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
    assert.match(clip.title(clip.start), /Assign ISO/);
    assert.match(clip.title(dial), /Turn the dial/);
  }
});

test('the before, recipe and result use the camera recording’s chapter boundaries', () => {
  const before = { text: 'CURRENT', start: 0, end: 1.5 };
  const result = { text: 'HALATION', start: 1.5, end: 3 };
  const library = { text: 'LIBRARY', start: 3, end: 5.4 };
  const glow = { text: 'HALATION', start: 5.4, end: 12 };
  const clip = cut('looks', recording(before, result, library, glow));
  assert.ok(clip);
  assert.equal(clip.start, before.start);
  assert.equal(clip.title(clip.start), 'Before');
  assert.equal(clip.title(result.start), 'CineStill 800T + halation');
  assert.equal(clip.title(library.start), 'CineStill 800T');
  assert.equal(clip.title(glow.start), 'CineStill 800T + halation');
  assert.equal(clip.end, glow.end);
  assert.equal(cut('looks', recording(library, glow))?.start, library.start);
  assert.equal(cut('looks', recording({ ...before, end: 2 }, library, glow))?.start, library.start);
});

test('a missing or truncated recipe chapter cannot play an unrelated shot', () => {
  const library = { text: 'LIBRARY', start: 0, end: 3.9 };
  const glow = { text: 'HALATION', start: 3.9, end: 9.6 };
  assert.equal(cut('looks', recording(library)), undefined);
  assert.equal(cut('looks', recording(library, { ...glow, start: 5 })), undefined);
  assert.equal(cut('looks', recording(library, { ...glow, end: 4 })), undefined);
});
