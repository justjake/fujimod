// Run at the repository root, comparing the tested merge to its exact base.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';

type Checks = { core: boolean; apple: boolean; android: boolean };
const all = { core: true, apple: true, android: true };

export function dependencies(root: string): string[] {
  // This is a standalone workspace. Cargo includes transitive dependencies
  // for all target platforms unless --filter-platform is specified.
  const metadata: { packages: { source: string | null; manifest_path: string }[] } = JSON.parse(
    execFileSync(
      'cargo',
      [
        'metadata',
        '--format-version=1',
        '--locked',
        '--all-features',
        '--manifest-path',
        join(root, 'apps/companion/core/Cargo.toml'),
      ],
      { encoding: 'utf8', maxBuffer: 32 * 1024 * 1024 },
    ),
  );
  const dirs = metadata.packages
    .filter((p) => p.source === null)
    .map((p) => relative(root, dirname(p.manifest_path)) + '/');
  if (!dirs.includes('apps/companion/core/')) throw new Error('Missing companion workspace');
  return dirs;
}

export function select(files: string[], before: string[], after: string[]): Checks {
  const dirs = new Set([
    ...before,
    ...after,
    '.cargo/',
    'scripts/ci/companion',
    '.github/actions/setup/',
  ]);
  const result = { core: false, apple: false, android: false };
  for (const file of files) {
    if (/\.md$/i.test(file)) continue;
    if (
      [
        'Cargo.toml',
        'mise.toml',
        'mise.lock',
        'rust-toolchain',
        'rust-toolchain.toml',
        '.github/workflows/checks.yml',
        '.github/workflows/pr-ci.yml',
        '.github/workflows/ci.yml',
      ].includes(file) ||
      [...dirs].some((dir) => file.startsWith(dir))
    )
      return all;
    if (file.startsWith('apps/companion/apple/')) result.apple = true;
    else if (file.startsWith('apps/companion/android/')) result.android = true;
    else if (file.startsWith('apps/companion/')) return all;
    else if (
      file.startsWith('apps/web/src/ui/camera-illustrations/') ||
      file.startsWith('apps/web/public/features/playback/img/')
    )
      result.apple = result.android = true;
  }
  return result;
}

export function plan(base?: string): Checks {
  if (!base) return all;
  const temp = mkdtempSync(join(tmpdir(), 'companion-'));
  try {
    const files = execFileSync('git', ['diff', '--name-only', '--no-renames', '-z', base, 'HEAD'], {
      encoding: 'utf8',
    }).split('\0');
    // A core or toolchain change already requires everything, including
    // when the app is first introduced and has no manifest on the base.
    if (select(files, [], ['apps/companion/core/']).core) return all;
    // Preserve workspace inheritance, relative paths and deleted crates.
    const archive = join(temp, 'base.tar');
    execFileSync('git', ['archive', '-o', archive, base], {
      env: { ...process.env, GIT_LFS_SKIP_SMUDGE: '1' },
    });
    execFileSync('tar', ['-xf', archive, '-C', temp]);
    return select(files, dependencies(temp), dependencies(process.cwd()));
  } catch (error) {
    console.warn('Could not resolve companion dependencies. Running all suites.', error);
    return all;
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === import.meta.filename) {
  for (const [suite, run] of Object.entries(plan(process.argv[2]))) console.log(`${suite}=${run}`);
}
