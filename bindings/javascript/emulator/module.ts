import type {
  BootInput,
  ControlInput,
  ExecutionPolicyName,
  MainModule,
  ModuleOptions,
} from './camera.generated.ts';

/** A loaded module. Its API and types are generated from the Rust bindings. */
export type EmulatorModule = MainModule;
export type Camera = EmulatorModule['Camera']['prototype'];
export type Frame = EmulatorModule['Frame']['prototype'];
export type Status = EmulatorModule['Status']['prototype'];

export interface ModuleFactoryOptions {
  wasmBinary: ArrayBuffer;
  locateFile(path: string): string;
  /** Instantiates `wasmBinary`, so the generated loader never fetches the module itself. */
  instantiateWasm(
    imports: WebAssembly.Imports,
    receive: (instance: WebAssembly.Instance, module: WebAssembly.Module) => void,
  ): object;
}

export type EmulatorModuleFactory = (options: ModuleFactoryOptions) => Promise<unknown>;

function record(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object';
}

/** Instantiate a generated module and select its execution policy and JIT tier. */
export async function instantiateEmulatorModule(
  factory: EmulatorModuleFactory,
  wasmBinary: ArrayBuffer,
  locateFile: (path: string) => string,
  options: ModuleOptions = {},
): Promise<EmulatorModule> {
  let failInstantiation: (reason: unknown) => void = () => {};
  const instantiationFailed = new Promise<never>((_, reject) => (failInstantiation = reject));
  const loaded = await Promise.race([
    factory({
      wasmBinary,
      locateFile,
      instantiateWasm(imports, receive) {
        WebAssembly.instantiate(wasmBinary, imports).then(
          ({ instance, module }) => receive(instance, module),
          failInstantiation,
        );
        return {};
      },
    }),
    instantiationFailed,
  ]);
  if (
    !record(loaded) ||
    typeof loaded.configure !== 'function' ||
    typeof loaded.Camera !== 'function'
  )
    throw new Error('Generated module has no camera bindings.');
  const module = loaded as unknown as EmulatorModule;
  await module.configure(options);
  return module;
}

/** Load an Emscripten module and its Wasm binary in browsers or workers. */
export async function loadEmulatorModule(
  moduleUrl: string | URL,
  wasmUrl: string | URL,
  options: ModuleOptions = {},
  fetcher: typeof fetch = fetch,
): Promise<EmulatorModule> {
  const base = globalThis.location?.href;
  const moduleHref =
    moduleUrl instanceof URL
      ? moduleUrl.href
      : base
        ? new URL(moduleUrl, base).href
        : new URL(moduleUrl).href;
  const wasmHref = new URL(wasmUrl, moduleHref).href;
  const [moduleResponse, wasmResponse] = await Promise.all([
    import(/* @vite-ignore */ moduleHref),
    fetcher(wasmHref),
  ]);
  if (!wasmResponse.ok) throw new Error(`Wasm binary request failed (${wasmResponse.status}).`);
  const loaded: unknown = moduleResponse;
  if (!record(loaded) || typeof loaded.default !== 'function')
    throw new Error('Generated module has no factory.');
  return instantiateEmulatorModule(
    loaded.default as EmulatorModuleFactory,
    await wasmResponse.arrayBuffer(),
    (path) => new URL(path, wasmHref).href,
    options,
  );
}

/** Byte inputs of a prepared run. The update container is the `dat` argument. */
export interface PreparedInputs {
  bootRom: Uint8Array;
  nand?: Uint8Array;
  settings?: Uint8Array;
  /** The camera's zstd-compressed NAND sections by section name, passed through unchanged. */
  camera?: Record<string, Uint8Array>;
}

interface ApplicationSession {
  lensMounted?: boolean;
  configurationId: string;
  overlays?: string[];
  settings?: Record<string, string>;
}

function applicationSession(value: unknown): value is ApplicationSession {
  return (
    record(value) &&
    Object.keys(value).every((key) =>
      ['configurationId', 'overlays', 'settings', 'lensMounted'].includes(key),
    ) &&
    (value.lensMounted === undefined || typeof value.lensMounted === 'boolean') &&
    (value.settings === undefined ||
      (record(value.settings) &&
        !Array.isArray(value.settings) &&
        Object.values(value.settings).every((setting) => typeof setting === 'string'))) &&
    typeof value.configurationId === 'string' &&
    value.configurationId.trim().length > 0 &&
    (value.overlays === undefined ||
      (Array.isArray(value.overlays) &&
        value.overlays.every((id: unknown) => typeof id === 'string' && id.trim().length > 0)))
  );
}

/**
 * Open an X-Processor Pro, 4 or 5 application from a stock update.
 * The bundled catalog selects an application handoff or X-Processor 5
 * loader and verifies the firmware identity. A boot ROM is not supplied.
 * After running the guest through startup, call camera.releaseBootInputs([])
 * to connect controls using the loaded calibration, even with no boot holds.
 */
export function createApplicationCamera(
  module: EmulatorModule,
  configurationId: string,
  update: Uint8Array,
  overlays: readonly string[] = [],
  settings?: Readonly<Record<string, string>>,
  lensMounted?: boolean,
): Camera {
  const document = JSON.stringify({
    schema: 1,
    prepared: { application: { configurationId, overlays, settings, lensMounted } },
    browser: {},
  });
  return module.Camera.fromPrepared(JSON.stringify({ document }), update, new Uint8Array());
}

/** Construct a camera the way its manifest declares. */
export function createCamera(
  module: EmulatorModule,
  config: unknown,
  dat: Uint8Array,
  construction: EmulatorManifest['construction'],
  inputs?: PreparedInputs,
): Camera {
  switch (construction) {
    case 'application':
      if (!applicationSession(config)) throw new Error('Invalid application session.');
      if (inputs) throw new Error('Application startup accepts only the firmware update.');
      return createApplicationCamera(
        module,
        config.configurationId,
        dat,
        config.overlays,
        config.settings,
        config.lensMounted,
      );
    case 'resolved':
      return module.Camera.fromResolved(JSON.stringify(config), dat);
    case 'session':
      return module.Camera.fromGraph(JSON.stringify(config), dat);
    case 'prepared':
      // The document is shipped as its exact text: re-serializing parsed JSON would
      // turn integral floats into integers, which the native identity check rejects.
      if (typeof config !== 'string') throw new Error('Prepared document must be JSON text.');
      if (!inputs) throw new Error('Prepared session requires a boot ROM.');
      return createPrepared(module, config, dat, inputs);
  }
}

/** Camera sections travel packed in one span, listed in the request in order. */
function createPrepared(
  module: EmulatorModule,
  request: string,
  update: Uint8Array,
  inputs: PreparedInputs,
): Camera {
  const sections = Object.entries(inputs.camera ?? {});
  const camera = new Uint8Array(sections.reduce((sum, [, bytes]) => sum + bytes.length, 0));
  sections.reduce((offset, [, bytes]) => {
    camera.set(bytes, offset);
    return offset + bytes.length;
  }, 0);
  const parsed: unknown = JSON.parse(request);
  if (!record(parsed)) throw new Error('Prepared request must be a JSON object.');
  const text = sections.length
    ? JSON.stringify({ ...parsed, camera: sections.map(([name, bytes]) => [name, bytes.length]) })
    : request;
  return module.Camera.fromPrepared(
    text,
    update,
    inputs.bootRom,
    inputs.nand,
    inputs.settings,
    sections.length ? camera : undefined,
  );
}

/** Whether a thrown error reports a failed guest rather than a refused host request. */
export function isGuestExecutionError(error: unknown): error is Error {
  return error instanceof Error && error.name === 'GuestExecutionError';
}

/** Validate the versioned manifest before fetching a module or binary. */
export function parseEmulatorManifest(value: unknown): EmulatorManifest {
  if (!record(value)) throw new Error('Invalid emulator manifest.');
  const manifest = value as unknown as EmulatorManifest;
  if (
    manifest.schema !== 1 ||
    manifest.abi !== 1 ||
    typeof manifest.module !== 'string' ||
    manifest.module.length === 0 ||
    typeof manifest.wasm !== 'string' ||
    manifest.wasm.length === 0 ||
    (manifest.wasmEncoding !== undefined && manifest.wasmEncoding !== 'gzip') ||
    !['resolved', 'session', 'prepared', 'application'].includes(manifest.construction) ||
    (manifest.construction === 'application' && !applicationSession(manifest.session)) ||
    (manifest.construction === 'prepared' &&
      (!record(manifest.prepared) ||
        typeof manifest.prepared.document !== 'string' ||
        typeof manifest.prepared.bootRom !== 'string')) ||
    (manifest.executionPolicy !== undefined &&
      !['interactive', 'exact'].includes(manifest.executionPolicy)) ||
    (manifest.rewind !== undefined && typeof manifest.rewind !== 'boolean') ||
    (manifest.jitThreshold !== undefined &&
      (!Number.isSafeInteger(manifest.jitThreshold) ||
        manifest.jitThreshold < 1 ||
        manifest.jitThreshold > 1_000_000)) ||
    (manifest.dmpCpuRenderer !== undefined && typeof manifest.dmpCpuRenderer !== 'boolean') ||
    !record(manifest.session) ||
    !Number.isSafeInteger(manifest.ticksPerSecond) ||
    manifest.ticksPerSecond <= 0 ||
    !Number.isSafeInteger(manifest.bootTicks) ||
    manifest.bootTicks < 0 ||
    (manifest.recTicks !== undefined &&
      (!Number.isSafeInteger(manifest.recTicks) || manifest.recTicks <= 0)) ||
    !Number.isSafeInteger(manifest.output) ||
    manifest.output < 0 ||
    manifest.output > 0xffffffff
  )
    throw new Error('Unsupported emulator manifest.');
  const firstBoot = manifest.firstBoot;
  if (firstBoot !== undefined) {
    if (
      manifest.construction !== 'application' ||
      !record(firstBoot) ||
      !Number.isSafeInteger(firstBoot.ticks) ||
      firstBoot.ticks < manifest.bootTicks ||
      !Array.isArray(firstBoot.presses)
    )
      throw new Error('Invalid first boot sequence.');
    let earliest = manifest.bootTicks;
    for (const press of firstBoot.presses) {
      if (
        !record(press) ||
        typeof press.id !== 'string' ||
        press.id.trim().length === 0 ||
        !Number.isSafeInteger(press.at) ||
        press.at < earliest ||
        !Number.isSafeInteger(press.release) ||
        press.release <= press.at ||
        press.release > firstBoot.ticks
      )
        throw new Error('Invalid first boot press.');
      earliest = press.release;
    }
  }
  if (manifest.observations !== undefined) {
    if (
      !Array.isArray(manifest.observations) ||
      manifest.observations.length > 64 ||
      manifest.observations.some(
        (observation: unknown) =>
          !record(observation) ||
          typeof observation.name !== 'string' ||
          !/^[a-zA-Z][a-zA-Z0-9_]*$/.test(observation.name) ||
          typeof observation.address !== 'string' ||
          !/^[0-9]+$/.test(observation.address) ||
          !Number.isSafeInteger(observation.size) ||
          (observation.size as number) < 1 ||
          (observation.size as number) > 4096,
      )
    )
      throw new Error('Invalid observation declaration.');
  }
  if (
    manifest.displays !== undefined &&
    (!Array.isArray(manifest.displays) ||
      manifest.displays.length < 2 ||
      new Set(manifest.displays).size !== manifest.displays.length ||
      manifest.displays.some(
        (output: unknown) =>
          !Number.isSafeInteger(output) ||
          (output as number) < 0 ||
          (output as number) > 0xffffffff,
      ))
  )
    throw new Error('Invalid emulator displays.');
  if (manifest.inputs !== undefined && !Array.isArray(manifest.inputs))
    throw new Error('Invalid emulator inputs.');
  if (
    manifest.usb !== undefined &&
    (!record(manifest.usb) || manifest.usb.kind !== 'exr2' || typeof manifest.usb.node !== 'string')
  )
    throw new Error('Invalid emulator USB configuration.');
  return manifest;
}

export interface EmulatorManifest {
  schema: 1;
  abi: 1;
  module: string;
  wasm: string;
  /** Set when `wasm` names a gzip-compressed module the loader inflates. */
  wasmEncoding?: 'gzip';
  construction: 'resolved' | 'session' | 'prepared' | 'application';
  /** Native prepared run: the document is JSON text, the boot ROM is raw bytes. */
  prepared?: { document: string; bootRom: string };
  /** Override the default policy for native-parity qualification bundles. */
  executionPolicy?: ExecutionPolicyName;
  /** Set false when a second machine image would exceed the browser heap. */
  rewind?: boolean;
  /** Compile a translated block after this many executions, within the module's code budget. */
  jitThreshold?: number;
  /** Select the CPU rasterizer for DMP command lists. */
  dmpCpuRenderer?: boolean;
  /** Application sessions name a bundled configurationId, optional overlays and initial settings. */
  session: Record<string, unknown>;
  ticksPerSecond: number;
  /** Guest ticks run before any REC check; prepared boots stop at REC and run none. */
  bootTicks: number;
  /** On an unsaved application start, press controls after calibration. All ticks are absolute. */
  firstBoot?: { ticks: number; presses: { id: string; at: number; release: number }[] };
  /** Prepared boots: the guest tick at which this bundle first reaches REC, for progress. */
  recTicks?: number;
  output: number;
  /**
   * Scanout outputs of a body with several displays (rear LCD, EVF): the one
   * that presented most recently is shown, the first before any presents.
   * Without it, `output` is shown.
   */
  displays?: number[];
  inputs?: ControlInput[];
  /** Optional external endpoint and boot inputs configured by the caller. */
  usb?: {
    kind: 'exr2';
    node: string;
    bootInputs?: BootInput[];
    initialPositions?: Record<string, string>;
  };
  observations?: { name: string; address: string; size: number }[];
}
