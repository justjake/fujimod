import assert from 'node:assert/strict';
import { test } from 'vite-plus/test';
import { cut, direction } from '../src/home/reel-direction.ts';
import type { ReelCue } from '../src/home/feature-media.ts';

function recording(...cues: ReelCue[]) {
  return { video: 'walkthrough.mp4', still: 'frame.webp', cues };
}

test('the panoramic shot ends before the next menu, regardless of chapter order', () => {
  const aspect = { text: 'ASPECT RATIO', start: 1, end: 4.2 };
  assert.deepEqual(
    cut('shooting', recording(aspect, { text: 'IMAGE QUALITY', start: 4.2, end: 7 })),
    { start: 1, end: 4.2, change: 3, rate: 0.35 },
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

test('the library cut includes the camera-developed photo and requires both chapters', () => {
  const library = { text: 'LIBRARY', start: 0, end: 3.9 };
  const glow = { text: 'HALATION', start: 3.9, end: 9.6 };
  assert.deepEqual(cut('looks', recording(library, glow)), {
    start: 0,
    end: 9.6,
    change: 3.9,
    rate: 0.55,
  });
  assert.equal(cut('looks', recording(library)), undefined);
  assert.equal(cut('looks', recording(library, { ...glow, end: 4 })), undefined);
});

test('the reference photograph clears before the selected recipe and stays off the result', () => {
  const clip = { start: 0, end: 9.6, change: 3.9, rate: 0.55 };
  assert.equal(direction('looks', clip, 0).photo, 1);
  for (const t of [1.5, 2.4, 4.9, 8.8]) assert.equal(direction('looks', clip, t).photo, 0);
  assert.equal(direction('looks', clip, 5.75).zoom, 1);
  assert.match(direction('looks', clip, 8.8).title, /CineStill 800T/);
});

test('a full 3:2 reference frame narrows to 65:24 before the LCD takes over', () => {
  const clip = { start: 0, end: 3.23, change: 2.03, rate: 0.35 };
  const shot = direction('shooting', clip, 0.9);
  assert.equal(shot.photo, 1);
  assert.ok(Math.abs(1.5 / (1 - shot.crop / 50) - 65 / 24) < 0.001);
  assert.equal(direction('shooting', clip, 1.4).photo, 0);
});
