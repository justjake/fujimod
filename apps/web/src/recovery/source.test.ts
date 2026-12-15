import { expect, test } from 'vite-plus/test';
import { recoverySource, recoverySources } from './source';

test('recovery looks up a verified mirror without depending on emulator support', () => {
  const source = recoverySource('X-T5', (id) => id === 'xt5-431');
  expect(source).toMatchObject({ id: 'xt5-431', model: 'X-T5', version: '4.31', bytes: 109365284 });
  expect(source?.sha256).toMatch(/^[a-f0-9]{64}$/);
  expect(recoverySource('X-E2', (id) => id === 'xe2-411')?.id).toBe('xe2-411');
  expect(recoverySource('X-E2S', (id) => id === 'xe2-411')).toBeUndefined();
});

test('an unavailable latest mirror never silently downgrades firmware', () => {
  expect(recoverySource('X-H2', (id) => id === 'xh2-533' || id === 'xh2-530')).toBeUndefined();
  expect(recoverySource('X-H2', (id) => id === 'xh2-530')?.id).toBe('xh2-530');
});

test('recovery sources cover cameras without a browser emulator', () => {
  const ids = recoverySources(() => true).map((source) => source.id);
  for (const id of ['xpro2-511', 'xh1-215', 'x100v-301', 'xt30ii-204']) expect(ids).toContain(id);
  expect(recoverySources((id) => id === 'xt5-431').map((source) => source.id)).toEqual(['xt5-431']);
});
