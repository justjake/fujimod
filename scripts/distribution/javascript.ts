/** Build and verify the installable JavaScript distribution. */
import { execFileSync, spawnSync } from 'node:child_process';
import {
  copyFileSync,
  cpSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { parseArgs } from 'node:util';
import { createHash } from 'node:crypto';
import { cargoComponents } from '../../apps/web/scripts/sbom/cargo.ts';
import { emulatorComponents, type EmulatorLinks } from '../../apps/web/scripts/sbom/emulator.ts';
import { rustStandardLibrary } from '../../apps/web/scripts/sbom/toolchain.ts';
import { mergeComponents } from '../../apps/web/scripts/sbom/bom.ts';

const root = fileURLToPath(new URL('../../', import.meta.url));
const bindings = join(root, 'bindings/javascript');
const emulatorFiles = [
  'index.js',
  'index.d.ts',
  'module.js',
  'module.d.ts',
  'buffers.js',
  'buffers.d.ts',
  'host-timings.js',
  'host-timings.d.ts',
  'node.mjs',
  'node.d.mts',
  'camera.generated.d.ts',
  'camera.mjs',
  'camera.wasm',
  'camera.d.ts',
  'dmp_webgpu.js',
  'dmp_webgpu_bg.wasm',
  'build.json',
  'NOTICE',
];

export function options(args: string[]): { out: string; sha: string } {
  const { values } = parseArgs({
    args,
    options: {
      out: { type: 'string' },
      sha: { type: 'string' },
    },
  });
  if (!values.out) throw new Error('--out is required.');
  if (!values.sha || !/^[0-9a-f]{40}$/.test(values.sha))
    throw new Error('--sha must be a full lowercase Git SHA.');
  return { out: resolve(values.out), sha: values.sha };
}

function run(command: string, args: string[], cwd = root): void {
  const result = spawnSync(command, args, { cwd, stdio: 'inherit' });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${command} exited ${result.status ?? result.signal}.`);
}

/** Copy only consumer code and assets, keeping build tools out of the package. */
export function stagePackage(source: string, destination: string, sha: string): void {
  const manifest = JSON.parse(readFileSync(join(source, 'package.json'), 'utf8')) as {
    name: string;
    version: string;
    description: string;
    license: string;
    type: string;
    exports: Record<string, string | { types: string; import: string }>;
    dependencies?: Record<string, string>;
  };
  mkdirSync(join(destination, 'dist/emulator'), { recursive: true });
  for (const name of ['index.js', 'index.d.ts'])
    copyFileSync(join(source, 'dist', name), join(destination, 'dist', name));
  for (const name of emulatorFiles)
    copyFileSync(join(source, 'dist/emulator', name), join(destination, 'dist/emulator', name));
  cpSync(join(source, 'dist/emulator/licenses'), join(destination, 'dist/emulator/licenses'), {
    recursive: true,
  });
  cpSync(join(source, 'pkg'), join(destination, 'pkg'), { recursive: true });
  for (const backend of ['webgl2', 'webgpu']) {
    for (const file of [
      'fujimod_simulation.js',
      'fujimod_simulation.d.ts',
      'fujimod_simulation_bg.wasm',
    ])
      if (statSync(join(destination, 'pkg/simulation', backend, file)).size === 0)
        throw new Error(`Empty simulation asset: ${backend}/${file}`);
  }
  copyFileSync(join(source, 'NOTICE'), join(destination, 'NOTICE'));
  copyFileSync(join(source, 'README.md'), join(destination, 'README.md'));
  copyFileSync(join(source, '../../LICENSE'), join(destination, 'LICENSE'));
  for (const entry of Object.values(manifest.exports)) {
    const files = typeof entry === 'string' ? [entry] : Object.values(entry);
    for (const file of files)
      if (statSync(join(destination, file)).size === 0)
        throw new Error(`Empty exported asset: ${file}`);
  }
  writeFileSync(
    join(destination, 'package.json'),
    JSON.stringify(
      {
        name: manifest.name,
        version: `${manifest.version}-dev.${sha}`,
        description: manifest.description,
        license: manifest.license,
        type: manifest.type,
        exports: manifest.exports,
        dependencies: manifest.dependencies ?? {},
        files: ['dist', 'pkg', 'NOTICE', 'LICENSE', 'README.md'],
        gitHead: sha,
      },
      null,
      2,
    ) + '\n',
  );
}

export function build(out: string, sha: string): string {
  const head = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).trim();
  if (head !== sha) throw new Error('--sha must match the checked-out source revision.');
  // The license inventory reads Cargo metadata offline. A target-filtered
  // cargo fetch omits some host dependencies that cargo metadata needs.
  for (const target of ['wasm32-unknown-unknown', 'wasm32-unknown-emscripten']) {
    execFileSync(
      'cargo',
      [
        'metadata',
        '--locked',
        '--manifest-path',
        'Cargo.toml',
        '--format-version',
        '1',
        '--filter-platform',
        target,
      ],
      { cwd: root, stdio: ['ignore', 'ignore', 'inherit'] },
    );
  }
  // Never package a previously instrumented or partially staged build.
  rmSync(join(bindings, 'pkg'), { recursive: true, force: true });
  rmSync(join(bindings, 'dist'), { recursive: true, force: true });
  run('pnpm', ['--filter', 'fujimod', 'run', 'build']);
  run(process.execPath, ['crates/simulation/build-web.ts']);
  run('pnpm', ['--filter', 'fujimod', 'run', 'stage:emulator', '--perf']);
  // The runtime builder refreshes the generated API before declarations are packaged.
  run('pnpm', ['exec', 'tsc', '-p', 'tsconfig.emulator.json'], bindings);
  const linkedDirectories: string[] = JSON.parse(
    readFileSync(join(bindings, '.tools/webusb/linked-crates.json'), 'utf8'),
  );
  const links: EmulatorLinks = JSON.parse(
    readFileSync(join(root, 'target/emulator/linked-crates.json'), 'utf8'),
  );
  const components = mergeComponents([
    ...cargoComponents(root, [
      {
        package: 'fujimod-javascript',
        target: 'wasm32-unknown-unknown',
        product: 'website',
        linkedDirectories,
      },
    ]),
    rustStandardLibrary(root, 'website'),
    ...emulatorComponents(root, links),
  ]);
  writeFileSync(
    join(bindings, 'pkg/distribution-sbom.json'),
    JSON.stringify({
      schema: 1,
      wasm: {
        'fujimod_bg.wasm': createHash('sha256')
          .update(readFileSync(join(bindings, 'pkg/fujimod_bg.wasm')))
          .digest('hex'),
        ...Object.fromEntries(
          Object.entries(links.modules).map(([name, value]) => [name, value.sha256]),
        ),
      },
      components: [...components.values()],
    }) + '\n',
  );
  const scratch = mkdtempSync(join(tmpdir(), 'fujimod-js-distribution-'));
  mkdirSync(out, { recursive: true });
  const artifact = join(out, 'fujimod-js.tgz');
  try {
    const staged = join(scratch, 'package');
    stagePackage(bindings, staged, sha);
    // npm's archive format is directly installable by npm and pnpm.
    run('npm', ['pack', '--ignore-scripts', '--pack-destination', scratch], staged);
    const archives = readdirSync(scratch).filter((name) => name.endsWith('.tgz'));
    if (archives.length !== 1) throw new Error('npm pack did not produce exactly one archive.');
    const packed = join(scratch, archives[0]!);
    const consumer = join(scratch, 'consumer');
    mkdirSync(consumer);
    writeFileSync(join(consumer, 'package.json'), '{"private":true,"type":"module"}\n');
    run(
      'npm',
      ['install', '--ignore-scripts', '--no-audit', '--no-fund', '--package-lock=false', packed],
      consumer,
    );
    copyFileSync(
      fileURLToPath(new URL('./javascript-smoke.ts', import.meta.url)),
      join(consumer, 'smoke.ts'),
    );
    run(process.execPath, ['smoke.ts', sha], consumer);
    // Publish only after the installed package succeeds outside the workspace.
    copyFileSync(packed, artifact);
    return artifact;
  } finally {
    rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const selected = options(process.argv.slice(2));
  console.log(build(selected.out, selected.sha));
}
