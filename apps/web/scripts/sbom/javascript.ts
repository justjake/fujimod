import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import type { Component } from './bom.ts';

/** Portable license evidence produced alongside the installable JavaScript package. */
export interface JavaScriptSbom {
  schema: 1;
  wasm: Record<string, string>;
  components: Component[];
}

export function readJavaScriptSbom(path: string): JavaScriptSbom {
  const result = JSON.parse(readFileSync(path, 'utf8')) as JavaScriptSbom;
  if (result.schema !== 1 || !result.wasm || !Array.isArray(result.components))
    throw Error('JavaScript package has no portable SBOM.');
  return result;
}

export function packageWebsiteComponents(pkg: string): Component[] {
  const evidence = readJavaScriptSbom(join(pkg, 'distribution-sbom.json'));
  const digest = createHash('sha256')
    .update(readFileSync(join(pkg, 'fujimod_bg.wasm')))
    .digest('hex');
  if (evidence.wasm['fujimod_bg.wasm'] !== digest)
    throw Error('JavaScript package SBOM does not match the USB Wasm.');
  return evidence.components.filter((component) => component.products.includes('website'));
}
