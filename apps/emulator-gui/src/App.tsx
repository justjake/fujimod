import { For, Show, createSignal, onCleanup, onSettled } from 'solid-js';
import type { PhysicalControls } from 'fujimod';
import { EmulatorWorkspace } from '@fujimod/emulator-ui/EmulatorWorkspace';
import { startSession } from '@fujimod/emulator-ui/session/controller';
import { sessionState } from '@fujimod/emulator-ui/session/state';
import { LoadingAssets } from '@fujimod/emulator-ui/LoadingAssets';
import type { EngineConfig } from '@fujimod/emulator-ui/engine/api';
import { faultFrom } from '@fujimod/emulator-ui/engine/fault';
import { shownError } from '@fujimod/emulator-ui/ui/shown-error';
import { mainScreen, nativePanel, otherScreens, type MainScreen, type OtherScreen } from './panel';
import { RemoteEngine } from '@fujimod/emulator-ui/engine/remote';
import { ViewportControls } from '@fujimod/emulator-ui/ViewportControls';
import type { NativeCamera, NativeCatalog, NativeSessionState } from './native';
import type {
  BootChoice,
  LauncherCamera,
  LauncherSetup,
  LaunchRequest,
  SessionTools,
} from './launch';
import { desktopBridge } from './desktop';
import { SCREEN_DIAGONAL_INCHES, actualScreenSize } from './screen-size';
import '@fujimod/emulator-ui/viewport-controls.css';
import './app.css';

const ACTUAL_SIZE_KEY = 'fujimod.emulator.actualSize';

export default function App() {
  const bridge = desktopBridge();
  const [state, setState] = createSignal(sessionState(), { equals: false });
  const [cameras, setCameras] = createSignal<LauncherCamera[]>([]);
  const [setups, setSetups] = createSignal<LauncherSetup[]>([]);
  const [firmware, setFirmware] = createSignal('');
  const [boot, setBoot] = createSignal<BootChoice>('stock');
  const [sdCard, setSdCard] = createSignal('');
  const [skipCache, setSkipCache] = createSignal(false);
  const [launcherError, setLauncherError] = createSignal('');
  const [pageError, setPageError] = createSignal('');
  const [busy, setBusy] = createSignal(false);
  const [screens, setScreens] = createSignal<OtherScreen[]>([]);
  const [viewfinderLive, setViewfinderLive] = createSignal(false);
  let viewfinder: HTMLCanvasElement | undefined;
  let split: MainScreen | undefined;
  const [runtime, setRuntime] = createSignal<ReturnType<typeof startSession>>();
  const [model, setModel] = createSignal('');
  const [realTime, setRealTime] = createSignal(false);
  const [tools, setTools] = createSignal<SessionTools>({ restartable: false });
  const [pointsPerInch, setPointsPerInch] = createSignal<number | null>(null);
  const [actualSize, setActualSize] = createSignal(
    globalThis.localStorage?.getItem(ACTUAL_SIZE_KEY) !== 'false',
  );
  const screenSize = () => {
    const ppi = pointsPerInch();
    if (!ppi || !actualSize()) return undefined;
    const aspect = lcd?.width && lcd.height ? lcd.width / lcd.height : 3 / 2;
    return actualScreenSize(ppi, aspect, SCREEN_DIAGONAL_INCHES);
  };
  /** Copy a message the person saw into the session log. */
  const logLine = (line: string) => void bridge?.log(line).catch(() => {});
  let viewer!: HTMLDivElement, lcd!: HTMLCanvasElement;
  let engine: RemoteEngine | undefined;
  const updateState = (write: (value: ReturnType<typeof sessionState>) => void) => {
    const value = state();
    write(value);
    setState(value);
  };

  async function startCamera(launched: NativeCamera) {
    updateState((value) => {
      value.idle = true;
      value.loading = true;
      value.promptVisible = false;
      value.message = 'Connecting to native emulator…';
    });
    setModel(launched.model);
    const photo = new RemoteEngine(launched.endpoint, (error) => {
      logLine(`engine error: ${shownError(error)}`);
      updateState((value) => {
        value.message = shownError(error);
        value.error = true;
      });
    });
    void photo.open().catch((error) => session.showFault(faultFrom(error)));
    engine = photo;
    // The X-H2 draws its rear LCD and its viewfinder through one output and
    // switches the size: a frame at the main LCD size goes to the LCD view,
    // any other size (the viewfinder, 1600x1200) to the viewfinder tile.
    const receive = photo.frames.bind(photo);
    photo.frames = (listener) =>
      receive((frame) => {
        if (!split || !('bitmap' in frame)) return listener(frame);
        if (frame.width === split.width && frame.height === split.height) {
          setViewfinderLive(false);
          return listener(frame);
        }
        if (!viewfinder) return;
        if (viewfinder.width !== frame.width || viewfinder.height !== frame.height) {
          viewfinder.width = frame.width;
          viewfinder.height = frame.height;
        }
        viewfinder.getContext('2d')?.drawImage(frame.bitmap, 0, 0);
        setViewfinderLive(true);
      });
    let catalog: NativeCatalog | undefined;
    let nativeState: NativeSessionState | undefined;
    let sessionInitialized = false;
    const session = startSession(
      state() as never,
      updateState as never,
      { viewer, lcd },
      {
        async createEngine() {
          return photo;
        },
        identity: () => ({
          camera: { id: launched.body, model: launched.model },
          firmwareSha256: launched.firmware,
          build: 'Native',
          modBuild: 'Native',
          canRestart: false,
          sceneInput: false,
        }),
        simulatorBuild: 'Native',
        restart: async () => {},
        fault() {},
        ready() {},
        cameraSaved() {},
      },
    );
    setRuntime(session);
    const bootWhenReady = () => {
      if (!catalog || !nativeState || sessionInitialized) return;
      sessionInitialized = true;
      void boot(nativeState, catalog);
    };
    const stopCatalog = photo.catalog((value) => {
      catalog = value;
      bootWhenReady();
    });
    const stopState = photo.sessionState((latest) => {
      nativeState = latest;
      bootWhenReady();
    });
    async function boot(initial: NativeSessionState, metadata: NativeCatalog | undefined) {
      const controls = metadata?.controls as PhysicalControls | undefined;
      if (!metadata || !controls) throw Error('The native camera catalog did not arrive.');
      const panel = nativePanel(metadata.body, initial.inputs, controls);
      setScreens(otherScreens(metadata.body));
      split = mainScreen(metadata.body);
      updateState((value) => {
        value.idle = false;
        value.panelVisible = true;
        value.toolbarVisible = true;
        value.camerasVisible = false;
        value.live = 'BOOTING';
        value.message = 'Booting camera…';
      });
      try {
        await session.boot(
          new ArrayBuffer(0),
          panel,
          controls,
          () => true,
          () => ({
            config: {
              firmwareId: metadata.firmware,
              bundle: '',
              sceneInput: false,
              camera: { id: metadata.body, revision: 0, modEnabled: false },
            } satisfies EngineConfig,
          }),
        );
        session.panel.resume();
        session.panel.synchronize(nativeState?.positions ?? initial.positions);
        stopState();
        stopCatalog();
      } catch (error) {
        session.showFault(faultFrom(error));
      }
    }
  }

  async function launch() {
    if (!bridge || busy()) return;
    setBusy(true);
    setLauncherError('');
    try {
      await startCamera(
        await bridge.openCamera({
          body: cameras().find((camera) => camera.firmware === firmware())?.body ?? '',
          firmware: firmware(),
          boot: boot(),
          sdCard: boot() === 'stock' ? undefined : sdCard() || undefined,
          skipBootCache: skipCache() || undefined,
        }),
      );
    } catch (error) {
      setLauncherError(shownError(error));
    } finally {
      setBusy(false);
    }
  }

  async function openSetup(path: string | undefined) {
    if (!bridge || !path || busy()) return;
    setBusy(true);
    setLauncherError('');
    try {
      await startCamera(await bridge.openSetup(path));
    } catch (error) {
      setLauncherError(shownError(error));
    } finally {
      setBusy(false);
    }
  }

  async function openCamera(request: LaunchRequest) {
    if (!bridge || busy()) return;
    setBusy(true);
    setLauncherError('');
    try {
      const launched = request.endpoint
        ? await bridge.connect(request.endpoint)
        : await bridge.launch(request);
      await startCamera(launched);
    } catch (error) {
      setLauncherError(shownError(error));
    } finally {
      setBusy(false);
    }
  }

  onSettled(() => {
    window.addEventListener('error', (event) => {
      setPageError(shownError(event.error ?? event.message));
      logLine(`page error: ${shownError(event.error ?? event.message)}`);
    });
    window.addEventListener('unhandledrejection', (event) => {
      setPageError(shownError(event.reason));
      logLine(`page error: ${shownError(event.reason)}`);
    });
    if (!bridge) return;
    void bridge
      .sessionTools()
      .then(setTools)
      .catch(() => {});
    const measure = () =>
      void bridge
        .pointsPerInch()
        .then(setPointsPerInch)
        .catch(() => {});
    measure();
    const stopScreenChanges = bridge.screenChanges(measure);
    void bridge
      .launcherCameras()
      .then((rows) => {
        setCameras(rows);
        setFirmware(rows[0]?.firmware ?? '');
      })
      .catch((error) => setLauncherError(shownError(error)));
    void bridge
      .launcherSetups()
      .then(setSetups)
      .catch((error) => setLauncherError(shownError(error)));
    void bridge.connection().then(async (endpoint) => {
      if (!endpoint) return;
      try {
        await startCamera(await bridge.connect(endpoint));
      } catch (error) {
        setLauncherError(shownError(error));
      }
    });
    void bridge.launchConnection().then((connection) => {
      if (!connection) return;
      void openCamera(connection).catch((error) => {
        setLauncherError(shownError(error));
        updateState((value) => {
          value.message = shownError(error);
          value.error = true;
        });
      });
    });
    return stopScreenChanges;
  });
  onCleanup(() => {
    runtime()?.dispose();
    void engine?.dispose();
    void bridge?.close();
  });

  return (
    <main
      class={['window', { 'actual-size': !!screenSize() }]}
      style={{
        '--screen-actual-width': `${screenSize()?.width ?? 0}px`,
        '--screen-actual-height': `${screenSize()?.height ?? 0}px`,
      }}
    >
      <h1 id="emulator-title" class="visually-hidden">
        Fujimod Emulator
      </h1>
      <EmulatorWorkspace
        state={state()}
        runtime={runtime()}
        bodyPreview=""
        labelledBy="emulator-title"
        workspace={() => {}}
        viewer={(element) => {
          viewer = element;
        }}
        lcd={(element) => {
          lcd = element;
        }}
        selectFile={() => {}}
        toolbar={
          <ViewportControls
            active={state().toolbarVisible}
            title={model()}
            speed={state().speed}
            realTime={realTime()}
            toggleRealTime={() => {
              const on = !realTime();
              void engine?.setRealTime(on).then(() => setRealTime(on));
            }}
            actualSize={actualSize()}
            toggleActualSize={
              pointsPerInch()
                ? () => {
                    const on = !actualSize();
                    globalThis.localStorage?.setItem(ACTUAL_SIZE_KEY, String(on));
                    setActualSize(on);
                  }
                : undefined
            }
            restart={tools().restartable ? () => void bridge?.restart() : undefined}
            showLog={tools().log ? () => void bridge?.revealLog() : undefined}
            modSupported={false}
            modEnabled={false}
            modDisabled
            selectMod={() => {}}
          />
        }
      >
        <Show when={!state().idle && screens().length}>
          <section class="screen-strip" aria-label="Other screens">
            <For each={screens()}>
              {(screen) => (
                <div
                  class={['screen-tile', { live: !!screen.streamed && viewfinderLive() }]}
                  style={{ 'aspect-ratio': screen.aspect }}
                >
                  <Show when={screen.streamed}>
                    <canvas
                      ref={(element) => {
                        viewfinder = element;
                      }}
                      aria-label={screen.name}
                    />
                  </Show>
                  <strong>{screen.name}</strong>
                  <span>{screen.status}</span>
                </div>
              )}
            </For>
          </section>
        </Show>
        <Show when={state().idle}>
          <section class="launcher" aria-labelledby="emulator-title">
            <Show
              when={bridge}
              fallback={
                <p class="status">
                  {launcherError() || 'Start the emulator with a native session.'}
                </p>
              }
            >
              <div class="launcher-heading">
                <h2>Open a camera</h2>
              </div>
              <label>
                <span>Camera</span>
                <select
                  value={firmware()}
                  onChange={(event) => setFirmware(event.currentTarget.value)}
                >
                  <For each={cameras()}>
                    {(camera) => (
                      <option value={camera.firmware}>
                        {camera.model} · {camera.version}
                      </option>
                    )}
                  </For>
                </select>
              </label>
              <Show when={cameras().length === 0}>
                <p class="status">No catalog firmware is available in the library.</p>
              </Show>
              <fieldset class="boot-choice">
                <legend>Boot</legend>
                <label class="boot-option">
                  <input
                    type="radio"
                    name="boot"
                    value="stock"
                    checked={boot() === 'stock'}
                    onChange={() => setBoot('stock')}
                  />
                  <span>
                    <strong>Stock</strong>
                  </span>
                </label>
                <label class="boot-option">
                  <input
                    type="radio"
                    name="boot"
                    value="sd-card"
                    checked={boot() === 'sd-card'}
                    onChange={() => setBoot('sd-card')}
                  />
                  <span>
                    <strong>SD card</strong>
                  </span>
                </label>
                <label class="boot-option">
                  <input
                    type="radio"
                    name="boot"
                    value="autostart"
                    checked={boot() === 'autostart'}
                    onChange={() => setBoot('autostart')}
                  />
                  <span>
                    <strong>Automatic boot</strong>
                  </span>
                </label>
              </fieldset>
              <Show when={boot() !== 'stock'}>
                <div class="file-row">
                  <button
                    type="button"
                    onClick={() =>
                      void bridge!.chooseSdCard().then((path) => path && setSdCard(path))
                    }
                  >
                    Choose SD card folder
                  </button>
                  <span>
                    {sdCard() ? sdCard().split(/[\\/]/).filter(Boolean).at(-1) : 'Release SD card'}
                  </span>
                </div>
              </Show>
              <label class="launcher-check">
                <input
                  type="checkbox"
                  checked={skipCache()}
                  onChange={(event) => setSkipCache(event.currentTarget.checked)}
                />
                Boot from scratch
              </label>
              <button
                class="primary"
                type="button"
                disabled={!firmware() || busy()}
                onClick={() => void launch()}
              >
                {busy() ? 'Opening…' : 'Open camera'}
              </button>
              <section class="setups" aria-labelledby="setups-title">
                <h3 id="setups-title">Setups</h3>
                <For each={setups()}>
                  {(setup) => (
                    <button
                      type="button"
                      class="setup"
                      disabled={busy()}
                      title={setup.path}
                      onClick={() => void openSetup(setup.path)}
                    >
                      <strong>{setup.name}</strong>
                      <span>{setup.body}</span>
                    </button>
                  )}
                </For>
                <button
                  type="button"
                  disabled={busy()}
                  onClick={() => void bridge!.chooseSetup().then((path) => openSetup(path))}
                >
                  Open setup…
                </button>
              </section>
              <Show when={launcherError()}>
                <p class="error" role="alert">
                  {launcherError()}
                </p>
              </Show>
            </Show>
            <Show when={state().loading}>
              <LoadingAssets assets={state().loadingAssets} />
            </Show>
          </section>
        </Show>
      </EmulatorWorkspace>
      <Show when={pageError()}>
        <pre class="page-error" role="alert">
          {pageError()}
        </pre>
      </Show>
    </main>
  );
}
