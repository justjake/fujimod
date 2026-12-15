import { BatteryCycleIcon } from '../ui/battery-cycle';
import {
  Match,
  Show,
  Switch,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  onSettled,
  untrack,
} from 'solid-js';
import { shownError } from '@fujimod/emulator-ui/ui/shown-error';
import type { CameraModel } from './camera-model';
import { CameraDetails } from './CameraDetails';
import { CameraStrip } from './CameraStrip';
import { CameraTools } from './CameraTools';
import { BugReports } from './reports/BugReports';
import { Wizard, toolAt, toolPath } from './routes';
import { ConsoleLog } from './ConsoleLog';
import { ToolDeck, type SavedCamera } from './ToolDeck';
import { CameraStore } from '../cameras/store';
import { GuideConnection, ServiceModeGuide } from './ServiceModeGuide';
import { serviceModeCameras, type ServiceModeCamera } from './service-mode-entry';
import { GettingStarted, type PathResults } from './GettingStarted';
import { executionSelection, bulkSupportError } from './captures/capture';
import { LeaveDebugMode } from './debug-mode/LeaveDebugMode';
import { debugModeOperations } from './debug-mode/operations';
import { createOwnerCountdown, type Countdown } from './owner-countdown';
import { ShareAlert, ownerChime } from './ShareAlert';
import { useWakeLock } from './wake-lock';
import { StateCaptures } from './captures/StateCaptures';
import { MapControls } from './captures/MapControls';
import type { CaptureSet } from './captures/capture';
import { createLogFiles, shelfCamera } from './log-file';
import { FileShelf, type AddFile } from '../files/shelf';
import { FilesPane } from '../files/FilesPane';
import { shelfContribute } from '../files/shelf-contribute';
import './workbench.css';

/** Dev Tools: the splash until a camera is known, then the workbench. */
export function Workbench(props: {
  model: CameraModel;
  usbSupported: boolean | undefined;
  initialWizard?: Wizard;
  remoteStatus?: string;
}) {
  const [selected, setSelected] = createSignal<string>();
  const [wizard, showWizard] = createSignal<Wizard | undefined>(props.initialWizard);
  // Each tool has its own path; Back returns to the previous one.
  function setWizard(tool: Wizard | undefined) {
    showWizard(tool);
    if (toolAt(location.pathname) !== tool) history.pushState(null, '', toolPath(tool));
  }
  const follow = () => showWizard(toolAt(location.pathname));
  onSettled(() => addEventListener('popstate', follow));
  onCleanup(() => globalThis.removeEventListener?.('popstate', follow));
  const [connecting, setConnecting] = createSignal(false);
  const [connectError, setConnectError] = createSignal('');
  const shelf = new FileShelf();
  const [captures, setCaptures] = createSignal<ReadonlyMap<string, CaptureSet>>(new Map());
  const [countdown, setCountdown] = createSignal<Countdown>();
  const owner = createOwnerCountdown(setCountdown);
  onCleanup(
    untrack(() => props.model.onOwnerCountdown((_camera, message) => owner.start(message))),
  );
  onCleanup(() => owner.cancel());

  const [savedCameras, setSavedCameras] = createSignal<readonly SavedCamera[]>();
  // The emulator's saved cameras, offered as simulated cameras.
  onSettled(() => {
    new CameraStore().list().then(
      (records) => setSavedCameras(records.map(({ id, name }) => ({ id, name }))),
      () => setSavedCameras([]),
    );
  });
  const [serviceCameras, setServiceCameras] = createSignal<readonly ServiceModeCamera[]>([]);
  onSettled(() => {
    serviceModeCameras().then(setServiceCameras, () => setServiceCameras([]));
  });
  const [guideModel, setGuideModel] = createSignal<string>();
  const cameras = () => props.model.cameras();
  const remotePeers = () =>
    cameras().reduce(
      (count, camera) =>
        camera.transport === 'remote' ? count : count + (camera.sharing?.peers.size ?? 0),
      0,
    );
  // A controller that leaves while the tab is hidden: browsers throttle hidden
  // tabs, so the strip turns amber on return and says when it happened.
  const [hidden, setHidden] = createSignal(false);
  const [interrupted, setInterrupted] = createSignal<number>();
  const visibility = () => setHidden(document.visibilityState === 'hidden');
  onSettled(() => document.addEventListener('visibilitychange', visibility));
  onCleanup(() => globalThis.document?.removeEventListener('visibilitychange', visibility));
  createEffect(
    () => ({ peers: remotePeers(), hidden: hidden() }),
    ({ peers, hidden }, previous) => {
      if (hidden && previous && peers < previous.peers && interrupted() === undefined)
        setInterrupted(Date.now());
      if (!hidden && previous && peers > previous.peers) setInterrupted(undefined);
    },
  );
  // A shared camera is only reachable while this computer stays awake.
  useWakeLock(() =>
    cameras().some((camera) => camera.transport !== 'remote' && Boolean(camera.sharing)),
  );
  // Follow the newest camera unless one is chosen; keep a chosen camera even once unplugged.
  createEffect(
    () => ({ ids: cameras().map((camera) => camera.id), current: selected() }),
    ({ ids, current }) => {
      if (!current || !ids.includes(current)) setSelected(ids.at(-1));
    },
  );
  const camera = createMemo(() => cameras().find((entry) => entry.id === selected()));
  const logs = createLogFiles(() => props.model.log(), cameras);
  const files = createMemo(() => [...shelf.files(), ...logs.files()]);
  /** Adds a tool's output to the Files pane under the camera the tool started on. */
  const fileFor =
    (id: string | undefined): AddFile =>
    (name, blob, meta) => {
      const current = cameras().find((entry) => entry.id === id);
      if (current) shelf.add(shelfCamera(current), name, blob, meta);
    };

  async function connect() {
    if (connecting()) return;
    ownerChime.unlock();
    setConnecting(true);
    setConnectError('');
    const known = new Set(cameras().map((entry) => entry.id));
    try {
      await props.model.connectUsb();
      const added = cameras().find((entry) => !known.has(entry.id));
      if (added) setSelected(added.id);
    } catch (error) {
      setConnectError(shownError(error));
    } finally {
      setConnecting(false);
    }
  }
  async function connectSimulated(savedCamera: string) {
    if (!props.model.connectSimulated || connecting()) return;
    setConnecting(true);
    setConnectError('');
    try {
      await props.model.connectSimulated(savedCamera);
    } catch (error) {
      setConnectError(shownError(error));
    } finally {
      setConnecting(false);
    }
  }
  const guideConnection = () => {
    if (props.usbSupported === false) return GuideConnection.Unsupported;
    if (connecting()) return GuideConnection.Choosing;
    const current = camera();
    return current?.present && current.transport === 'usb'
      ? GuideConnection.Connected
      : GuideConnection.Disconnected;
  };
  // Depend on the camera's id only: a session changes the camera's fields.
  const usbCamera = createMemo(() => {
    const current = camera();
    return current?.transport === 'usb' ? current.id : undefined;
  });
  const operations = createMemo(() => {
    const id = usbCamera();
    if (!id) return undefined;
    return debugModeOperations((tool, operation) =>
      props.model.withSession(id, tool, (session) => operation(session.debug)),
    );
  });
  const leave = () =>
    operations() && {
      leave(progress: (line: string) => void) {
        const debug = operations();
        const firmwareId = executionSelection(camera()?.identity)?.firmware.id;
        if (!debug || !firmwareId) throw Error(bulkSupportError(camera()?.identity));
        return debug.leave(firmwareId, progress);
      },
    };
  const [paths, setPaths] = createSignal<ReadonlyMap<string, PathResults>>(new Map());
  const cameraPath = () => paths().get(selected() ?? '') ?? {};
  function updatePath(update: (current: PathResults) => PathResults) {
    const id = selected();
    if (!id) return;
    setPaths((map) => new Map(map).set(id, update(map.get(id) ?? {})));
  }
  const closeWizard = () => setWizard(undefined);
  const cameraCaptures = () => captures().get(selected() ?? '');
  function updateCaptures(set: CaptureSet) {
    const id = selected();
    if (id) setCaptures((map) => new Map(map).set(id, set));
  }

  return (
    <div class="wb">
      <ShareAlert
        cameras={cameras()}
        chime={ownerChime}
        connecting={connecting()}
        onReconnect={() => void connect()}
      />
      <Show when={!hidden() && interrupted()}>
        {(at) => (
          <div class="wb-remote-use wb-interrupted" role="status">
            A remote connection ended at{' '}
            {new Date(at()).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })} while
            this tab was in the background. Keep this tab in front and your computer on to stay
            connected.
          </div>
        )}
      </Show>
      <Show when={!interrupted() && remotePeers()}>
        <div class="wb-remote-use" role="status">
          Your camera is being used remotely. Keep this tab in front and your computer on to stay
          connected.
        </div>
      </Show>
      <Show when={countdown()}>
        {(state) => (
          <div class="wb-countdown" role="status" aria-live="polite">
            <span>{state().message}</span>
            <strong>{state().remaining}</strong>
          </div>
        )}
      </Show>
      <Show
        when={cameras().length || (props.usbSupported !== undefined && wizard())}
        fallback={
          <>
            <Show when={props.remoteStatus}>
              {(status) => (
                <p class="wb-status" role="status">
                  {status()}
                </p>
              )}
            </Show>
            <ToolDeck
              busy={connecting()}
              usbSupported={props.usbSupported}
              onServiceMode={() => setWizard(Wizard.Service)}
              onConnect={() => void connect()}
              savedCameras={savedCameras()}
              simulationAvailable={props.model.connectSimulated !== undefined}
              error={connectError()}
              onSimulated={(savedCamera) => void connectSimulated(savedCamera)}
            />
          </>
        }
      >
        <Show when={cameras().length}>
          <CameraStrip
            cameras={cameras()}
            selected={selected()}
            connecting={connecting()}
            onSelect={setSelected}
            onConnect={() => void connect()}
          />
        </Show>
        <Show when={camera()?.serviceMode && camera()?.present}>
          <div class="wb-service" role="alert">
            <strong>Service mode</strong>
            <span>
              Switching the camera off in service mode restores factory settings.{' '}
              <BatteryCycleIcon />
              Remove the battery to leave service mode.
            </span>
          </div>
        </Show>
        <div class="wb-bench">
          <aside class="wb-tools" aria-label="Tools">
            <div class="wb-tools-scroll">
              <Show when={connectError()}>
                <p class="wb-status" role="alert">
                  {connectError()}
                </p>
              </Show>
              <Switch>
                <Match when={wizard() === Wizard.Service}>
                  <ServiceModeGuide
                    connection={guideConnection()}
                    cameras={serviceCameras()}
                    model={guideModel() ?? camera()?.identity?.product}
                    onModelChanged={setGuideModel}
                    onConnect={() => void connect()}
                    onClose={closeWizard}
                  />
                </Match>
                <Match when={wizard() === Wizard.Disable}>
                  <LeaveDebugMode
                    connected={guideConnection() === GuideConnection.Connected}
                    operation={leave()}
                    onClose={closeWizard}
                  />
                </Match>
                <Match when={wizard() === Wizard.StateCaptures}>
                  <StateCaptures
                    camera={camera()}
                    model={props.model}
                    set={cameraCaptures()}
                    onSet={updateCaptures}
                    onFile={fileFor(selected())}
                    onConnect={() => void connect()}
                    onClose={closeWizard}
                  />
                </Match>
                <Match when={wizard() === Wizard.MapControls}>
                  <MapControls
                    camera={camera()}
                    model={props.model}
                    set={cameraCaptures()}
                    onSet={updateCaptures}
                    onFile={fileFor(selected())}
                    onConnect={() => void connect()}
                    onClose={closeWizard}
                  />
                </Match>
                <Match when={camera()?.readingIdentity}>
                  <p class="wb-loading" role="status">
                    Reading camera details…
                  </p>
                </Match>
                <Match when={camera()}>
                  {(current) => (
                    <>
                      <CameraDetails camera={current()} model={props.model} />
                      <GettingStarted
                        camera={current()}
                        model={props.model}
                        results={cameraPath()}
                        onResults={updatePath}
                        onFile={fileFor(current().id)}
                        debug={operations()}
                        onWizard={setWizard}
                      />
                      <BugReports
                        camera={current()}
                        model={props.model}
                        onFile={fileFor(current().id)}
                      />
                      <CameraTools
                        camera={current()}
                        model={props.model}
                        onFile={fileFor(current().id)}
                        onWizard={setWizard}
                      />
                    </>
                  )}
                </Match>
              </Switch>
              <div class="wb-foot">
                <button class="wb-text" onClick={() => setWizard(Wizard.Service)}>
                  Service mode instructions
                </button>
                <a class="wb-text" href="../bug/">
                  Bug report
                </a>
              </div>
            </div>
            <FilesPane
              files={files()}
              newest={shelf.newest()}
              onRemove={(file) =>
                logs.isLog(file) ? logs.remove(file.camera.id) : shelf.remove(file.key)
              }
              onRemoveCamera={(id) => {
                shelf.removeCamera(id);
                logs.remove(id);
              }}
              contribute={shelfContribute}
            />
          </aside>
          <ConsoleLog
            entries={props.model.log()}
            cameras={cameras()}
            onClear={() => props.model.clearLog()}
          />
        </div>
      </Show>
    </div>
  );
}
