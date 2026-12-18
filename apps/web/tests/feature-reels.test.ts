import assert from 'node:assert/strict';
import { test } from 'vite-plus/test';
import { cut } from '../src/home/reel-direction.ts';
import { validateFeatureMedia, type ReelCue } from '../src/home/feature-media.ts';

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
    assert.equal(clip.angle?.(dial), undefined);
    assert.match(clip.title(dial), /Turn the EV dial/);
  }
});

test('the streetlamp stays in capture order through strength, size and playback', () => {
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

test('the top plate turns to the recorded index and tracks seeks in both directions', () => {
  const stop = (start: number, thirds: number, ratio: string) => ({
    text: 'EV DIAL',
    start,
    end: start + 2,
    dial: { thirds, ratio },
  });
  const media = recording(
    { text: 'UNLOCKED CONTROLS', start: 0, end: 5 },
    { text: 'EV DIAL', start: 5, end: 6 },
    stop(6, 0, '3:2'),
    stop(8, -6, '65:24'),
    stop(10, 0, '3:2'),
    stop(12, 9, '1:1'),
    { text: 'CHECK FOR UPDATES', start: 14, end: 16 },
  );
  const clip = cut('controls', media);
  assert.ok(clip?.angle);
  assert.equal(clip.end, 14);
  assert.equal(clip.angle(5.9), undefined);
  assert.equal(Math.abs(clip.angle(6)!), 0);
  assert.ok(Math.abs(clip.angle(7.7)! - 45) < 0.01);
  assert.equal(clip.angle(12), -135);
  assert.equal(clip.title(12), 'EV dial +3 · 1:1');
  assert.equal(clip.angle(8), 90);
  assert.equal(clip.title(8), 'EV dial −2 · 65:24');
  assert.equal(clip.title(10), 'EV dial 0 · 3:2');
  const manifest = {
    schema: 1,
    cards: {},
    reels: {
      controls: { ...media, video: 'a'.repeat(24) + '.mp4', still: 'a'.repeat(24) + '.webp' },
    },
  };
  validateFeatureMedia(manifest);
  media.cues[2] = stop(6, 10, '3:2');
  assert.throws(() => validateFeatureMedia(manifest), /Invalid reel media/);
});
