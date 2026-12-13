import assert from 'node:assert/strict';
import test from 'node:test';
import { plan, select } from './companion.ts';

const none = { core: false, apple: false, android: false };
const all = { core: true, apple: true, android: true };
const check = (...paths: string[]) => select(paths, ['crates/removed/'], ['crates/transitive/']);

await test('both graphs count, including deleted and newly introduced dependencies', () => {
  for (const file of [
    'crates/removed/src/lib.rs',
    'crates/transitive/build.rs',
    'apps/companion/core/Cargo.lock',
    'Cargo.toml',
    '.cargo/config.toml',
    'mise.toml',
  ]) {
    assert.deepEqual(check(file), all, file);
  }
  assert.deepEqual(plan(), all);
});

await test('unrelated crates, similar names, website and documentation skip native builds', () => {
  assert.deepEqual(
    check(
      'crates/transitive-other/src/lib.rs',
      'apps/web/src/home.ts',
      'apps/companion/apple/README.md',
      'crates/transitive/README.md',
    ),
    none,
  );
});

await test('platform changes are independent and shared assets select both shells', () => {
  const swift = 'apps/companion/apple/Sources/Review.swift';
  const kotlin = 'apps/companion/android/build.gradle.kts';
  assert.deepEqual(check(swift), { ...none, apple: true });
  assert.deepEqual(check(kotlin), { ...none, android: true });
  for (const paths of [
    [swift, kotlin],
    ['apps/web/public/features/playback/img/15.webp'],
    ['apps/web/src/ui/camera-illustrations/X70.generated.svg'],
  ]) {
    assert.deepEqual(check(...paths), { ...none, apple: true, android: true });
  }
});
