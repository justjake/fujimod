import { spawnSync } from 'node:child_process';
import { existsSync, lstatSync, realpathSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

/** An explicitly selected installed package is immutable; absent packages use source builds. */
export function useInstalledBindings(packageRoot: string | undefined, bindings: string): boolean {
  if (!packageRoot || !existsSync(packageRoot)) {
    for (const name of ['dist', 'pkg'])
      if (existsSync(join(bindings, name)) && lstatSync(join(bindings, name)).isSymbolicLink())
        throw Error('Linked build outputs require an explicit FUJIMOD_JAVASCRIPT_PACKAGE.');
    return false;
  }
  for (const name of ['dist', 'pkg'])
    if (realpathSync(join(packageRoot, name)) !== realpathSync(join(bindings, name)))
      throw Error(`Selected JavaScript package does not match ${name}.`);
  for (const name of ['dist/index.js', 'pkg/fujimod_bg.wasm', 'pkg/distribution-sbom.json'])
    if (!statSync(join(packageRoot, name)).size)
      throw Error(`Empty JavaScript package asset: ${name}`);
  return true;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const bindings = resolve(import.meta.dirname, '../../../bindings/javascript');
  if (!useInstalledBindings(process.env.FUJIMOD_JAVASCRIPT_PACKAGE, bindings)) {
    const result = spawnSync('pnpm', ['--filter', 'fujimod', 'run', 'build'], {
      cwd: resolve(bindings, '../..'),
      stdio: 'inherit',
    });
    if (result.error) throw result.error;
    if (result.status !== 0) process.exit(result.status ?? 1);
  }
}
