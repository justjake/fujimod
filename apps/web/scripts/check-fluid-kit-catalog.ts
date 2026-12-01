import assert from 'node:assert/strict';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { CASES, PACKAGES } from '../src/docs/fluid-kit-cases.ts';

const clone = process.argv[2];
if (!clone) throw new Error('Pass the path to a Fluid Kit checkout.');
const catalog = resolve(clone, 'apps/docs/src/playground/cases.ts');
const upstream = await import(pathToFileURL(catalog).href);
assert.deepEqual(PACKAGES, upstream.PACKAGES);
assert.deepEqual(CASES, upstream.CASES);
console.log(`Matched ${CASES.length} cases in ${PACKAGES.length} packages.`);
