import { cargoComponents } from './cargo.ts';
import { mergeComponents, type Component } from './bom.ts';
import { emscriptenRuntime, rustStandardLibrary } from './toolchain.ts';

type WasmModule = 'camera.wasm' | 'dmp_webgpu_bg.wasm';

export interface EmulatorLinks {
  rust: string;
  emscripten: string;
  perf: boolean;
  modules: Record<WasmModule, { sha256: string; linkedDirectories: string[] }>;
}

/** Resolve linker evidence while the matching compiler sources are available. */
export function emulatorComponents(root: string, links: EmulatorLinks, webgpu = true): Component[] {
  const emulator = cargoComponents(root, [
    {
      package: 'fujimod-emulator-javascript',
      target: 'wasm32-unknown-emscripten',
      product: 'emulator',
      features: links.perf ? ['perf'] : [],
      linkedDirectories: links.modules['camera.wasm'].linkedDirectories,
    },
    ...(webgpu
      ? [
          {
            package: 'fujimod-emulator-ip-dmp-webgpu',
            target: 'wasm32-unknown-unknown',
            product: 'emulator' as const,
            linkedDirectories: links.modules['dmp_webgpu_bg.wasm'].linkedDirectories,
          },
        ]
      : []),
  ]);
  const components = mergeComponents([
    ...emulator,
    rustStandardLibrary(root, 'emulator', links.rust),
    emscriptenRuntime(root, links.emscripten),
  ]);
  return [...components.values()];
}
