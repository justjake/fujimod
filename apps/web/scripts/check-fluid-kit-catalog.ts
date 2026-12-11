import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { CASES, PACKAGES } from '../src/docs/fluid-kit-cases.ts';
import { tapStepTargets } from '../src/docs/fluid-kit-step-targets.ts';

const clone = process.argv[2];
if (!clone) throw new Error('Pass the path to a Fluid Kit checkout.');
const catalog = resolve(clone, 'apps/docs/src/playground/cases.ts');
const upstream = await import(pathToFileURL(catalog).href);
assert.deepEqual(PACKAGES, upstream.PACKAGES);
assert.equal(CASES.length, upstream.CASES.length);
for (const [index, { expect, ...entry }] of CASES.entries()) {
  const { expect: original, ...reference } = upstream.CASES[index];
  assert.deepEqual(entry, reference);
  assert.doesNotMatch(expect, /--(?:lb|fk)-/);
  if (!/--(?:lb|fk)-/.test(original)) assert.equal(expect, original);
}
for (const [id, targets] of Object.entries(tapStepTargets)) {
  const example = CASES.find((entry) => entry.id === id);
  assert.ok(example, `Unknown native step driver: ${id}`);
  assert.deepEqual(targets.labels, example.steps, `Native step order differs for ${id}`);
}
console.log(`Matched ${CASES.length} cases in ${PACKAGES.length} packages.`);
