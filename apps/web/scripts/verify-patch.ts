import { readFile } from 'node:fs/promises';
import assert from 'node:assert/strict';
import { inspectPatch, patch, rescueCardPaths, rescuePatch } from '../src/patch/patcher.ts';
const [base, compiled, expected, updateFilename] = process.argv.slice(2);
const [stock, program] = await Promise.all([readFile(base), readFile(compiled)]);
if (inspectPatch(program).set === 'rescue') {
  // A rescue patch: `expected` is the rescue SD card directory.
  const outputs = await rescuePatch(stock, program);
  for (const name of ['ffinit', 'block0'] as const)
    assert.deepEqual(
      Buffer.from(outputs[name]),
      await readFile(`${expected}/${rescueCardPaths[name]}`),
    );
  console.log(`JavaScript/Python byte-for-byte match: ${outputs.metadata.firmware} rescue SD card`);
} else {
  const outputs = await patch(stock, program);
  for (const name of ['ffboot', 'ffsys'] as const)
    assert.deepEqual(Buffer.from(outputs[name]), await readFile(`${expected}/${name}.bin`));
  if (outputs.fpupdate) {
    assert.ok(updateFilename, 'An installable patch needs the update file name.');
    assert.deepEqual(
      Buffer.from(outputs.fpupdate),
      await readFile(`${expected}/${updateFilename}`),
    );
  }
  console.log(`JavaScript/Python byte-for-byte match: ${outputs.metadata.firmware}`);
}
