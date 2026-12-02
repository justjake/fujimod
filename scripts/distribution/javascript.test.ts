import assert from 'node:assert/strict';
import { test } from 'node:test';
import { build, options } from './javascript.ts';

await test('JavaScript distribution requires an output directory and a full source SHA', () => {
  const sha = '1a'.repeat(20);
  assert.equal(options(['--out', 'target/packages', '--sha', sha]).sha, sha);
  assert.throws(() => options(['--sha', sha]), /--out/);
  for (const invalid of ['main', '1234567', 'A'.repeat(40), 'g'.repeat(40)])
    assert.throws(() => options(['--out', 'target/packages', '--sha', invalid]), /full lowercase/);
  assert.throws(
    () => options(['--out', 'target/packages', '--sha', sha, '--skip-build']),
    /Unknown option/,
  );
});

await test('JavaScript distribution refuses a mismatched revision before building', () => {
  assert.throws(() => build('target/distribution', '0'.repeat(40)), /checked-out source revision/);
});
