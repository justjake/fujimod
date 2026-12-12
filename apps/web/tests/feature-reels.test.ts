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

test('the dial shot starts at setup, keeps the full assignment and ends before updates', () => {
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
    assert.equal(clip.start, offset);
    assert.equal(clip.end, dial + 2.9);
    assert.match(clip.title(clip.start), /Reassign the EV dial/);
    assert.match(clip.title(dial), /Turn the EV dial/);
  }
});

test('the bridge stays in capture order through strength, size and playback', () => {
  const before = { text: 'CURRENT', start: 0, end: 2 };
  const strength = { text: 'HALATION', start: 2, end: 7 };
  const size = { text: 'SIZE', start: 7, end: 12 };
  const comparison = { text: 'CURRENT', start: 12, end: 14 };
  const result = { text: 'HALATION', start: 14, end: 17 };
  const clip = cut('looks', recording(before, strength, size, comparison, result));
  assert.ok(clip);
  assert.equal(clip.start, before.start);
  assert.equal(clip.title(clip.start), 'Halation off');
  assert.equal(clip.title(strength.start), 'Halation strength');
  assert.equal(clip.title(size.start), 'Halation size');
  assert.equal(clip.title(comparison.start), 'Halation off');
  assert.equal(clip.title(result.start), 'Halation on');
  assert.equal(clip.end, result.end);
  assert.equal(cut('looks', recording(before, strength, result)), undefined);
  assert.equal(
    cut('looks', recording(before, strength, size, comparison, { ...result, start: 15 })),
    undefined,
  );
});

test('a missing or truncated recipe chapter cannot play an unrelated shot', () => {
  const library = { text: 'LIBRARY', start: 0, end: 3.9 };
  const glow = { text: 'HALATION', start: 3.9, end: 9.6 };
  assert.equal(cut('looks', recording(library, glow))?.end, glow.end);
  assert.equal(cut('looks', recording(library)), undefined);
  assert.equal(cut('looks', recording(library, { ...glow, start: 5 })), undefined);
  assert.equal(cut('looks', recording(library, { ...glow, end: 4 })), undefined);
});
