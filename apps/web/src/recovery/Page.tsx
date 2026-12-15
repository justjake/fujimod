import { BatteryCycleIcon } from '../ui/battery-cycle';
import { PowerComboKeys } from '@fujimod/emulator-ui/ui/power-combo';
import { For, Show, createEffect, createMemo, createSignal, onSettled } from 'solid-js';
import { downloadBlob } from '@fujimod/emulator-ui/ui/download';
import { zipBlob } from '@fujimod/emulator-ui/archive';
import { catalog as reference, initialize } from 'fujimod';
import { shownError } from '@fujimod/emulator-ui/ui/shown-error';

import { recoverySource } from './source';
import type { MirroredFirmware } from '../cameras/fetch-firmware';
import { recoveryCameras, recoveryPlan } from './identify';
import type { LibraryFirmware } from '../cameras/store';
import { FirmwarePicker } from '../cameras/FirmwarePicker';
import { createFirmwareLibrary, type FirmwareLibrary } from '../cameras/firmware-library';
import { firmwareDownloads } from '../cameras/firmware-downloads';
import type { Catalog, Firmware } from '../catalog';
import { Steps, Step, FileList } from '../install/Steps';
import { FormatGuide } from '../install/FormatGuide';
import { FirmwareDownloads, type DownloadRow } from '../cameras/FirmwareDownloads';
import '../cameras/launcher.css';
import { buildSdCardUtility, type SdCardUtilityDownload } from './card';
import { SiteFrame } from '../ui/SiteFrame';
import './recovery.css';
import { firmwareDownloadName } from '../firmware-download';

declare const __FUJIMOD_BUILD_SHA__: string;
declare const __FUJIMOD_INITIAL_CATALOG__: Catalog;

export default function Recovery() {
  const library = createFirmwareLibrary();
  return (
    <SiteFrame class="recovery">
      <main>
        <h1>Recovery</h1>
        <RecoveryForm library={library} />
      </main>
    </SiteFrame>
  );
}

export function RecoveryForm(props: { library: FirmwareLibrary; model?: string }) {
  const { library, model } = props;
  const store = library.store;
  const [supportedVersions, setSupportedVersions] = createSignal<string[]>([]);
  const [catalogReady, setCatalogReady] = createSignal(false);
  const [error, setError] = createSignal('');
  const [building, setBuilding] = createSignal(false);
  const [buildError, setBuildError] = createSignal('');
  const [downloadType, setDownloadType] = createSignal<SdCardUtilityDownload>('system');
  const [cameras, setCameras] = createSignal<DownloadRow[]>([]);
  const [mirrored, setMirrored] = createSignal<Firmware[]>([]);
  const [mirrorSelection, setMirrorSelection] = createSignal('');
  const [source, setSource] = createSignal<MirroredFirmware>();
  const [mirrorFailed, setMirrorFailed] = createSignal(false);
  const direct = () => (mirrorFailed() ? undefined : source());
  const [fetching, setFetching] = createSignal(false);

  const chosen = () => library.chosen();
  createEffect(
    () => library.selected(),
    () => {
      setBuildError('');
      setDownloadType('system');
    },
  );
  // Read files and boot buttons from the Wasm catalog before building the SD card.
  const plan = createMemo(() => {
    const id = direct()?.id ?? chosen()?.firmwareId;
    return catalogReady() && id ? recoveryPlan(id) : undefined;
  });

  onSettled(() => {
    initialize()
      .then(() => {
        setCameras(recoveryCameras().filter((camera) => !model || camera.model === model));
        if (model) {
          const supported = reference
            .firmwareVersions()
            .filter((f) => f.product === model && recoveryPlan(f.firmware_id).canBuild);
          setSupportedVersions(supported.map((f) => f.version));
          setSource(recoverySource(model, (id) => supported.some((f) => f.firmware_id === id)));
        } else
          setMirrored(
            __FUJIMOD_INITIAL_CATALOG__.firmwares
              .filter((firmware) => {
                if (!firmwareDownloads[firmware.id]) return false;
                const recovery = recoveryPlan(firmware.id);
                return recovery.canBuild || recovery.greenLedFiles.length > 0;
              })
              .sort(
                (a, b) =>
                  a.model.localeCompare(b.model, 'en', { numeric: true }) ||
                  b.version.localeCompare(a.version, 'en', { numeric: true }),
              ),
          );
        setCatalogReady(true);
      })
      .catch((caught: unknown) => setError(shownError(caught)));
  });

  async function importMirroredFirmware() {
    const firmware = mirrored().find((entry) => entry.id === mirrorSelection());
    if (!firmware || !library.ready() || library.busy() || building()) return;
    setFetching(true);
    try {
      await library.get(firmware);
    } catch {
      // The firmware picker displays the library's error.
    } finally {
      setFetching(false);
    }
  }

  async function download(kind: SdCardUtilityDownload) {
    if (building() || library.busy() || !library.ready()) return;
    let firmware: LibraryFirmware | undefined = chosen();
    const mirror = direct();
    if (mirror) {
      setFetching(true);
      try {
        firmware = await library.get(mirror);
      } catch {
        // Only ask for a local copy when the verified mirror cannot be used.
        setMirrorFailed(true);
        return;
      } finally {
        setFetching(false);
      }
    }
    if (!firmware) return;
    setBuildError('');
    setDownloadType(kind);
    setBuilding(true);
    try {
      const bytes = new Uint8Array(await store.firmwareBytes(firmware.sha256));
      const files = buildSdCardUtility(firmware.firmwareId, bytes, kind);
      const zip = await zipBlob(
        files.map((entry) => ({ path: entry.name, data: new Blob([entry.data]) })),
      );
      const release = reference
        .firmwareVersions()
        .find((entry) => entry.firmware_id === firmware.firmwareId);
      if (!release) throw Error('Firmware is not in the catalog.');
      downloadBlob(
        zip,
        firmwareDownloadName(
          kind === 'green-led' ? 'green-led' : 'recovery',
          kind === 'green-led' ? 'green-led' : 'sd-card-recovery',
          { model: release.product, version: release.version },
          __FUJIMOD_BUILD_SHA__,
        ),
      );
    } catch (caught) {
      setBuildError(shownError(caught));
    } finally {
      setBuilding(false);
    }
  }

  return (
    <Show
      when={!model || (catalogReady() && supportedVersions().length > 0)}
      fallback={
        <p class="recovery-dim" role="status">
          {error() ||
            (catalogReady()
              ? 'Recovery images are not available for the ' + model + ' yet.'
              : 'Checking recovery support…')}
        </p>
      }
    >
      <p class="recovery-lead">
        If your camera is unresponsive after flashing custom firmware, boot it from an SD card and
        reflash the official firmware.
      </p>

      <Show when={direct()}>
        {(firmware) => (
          <div class="recovery-action">
            <button
              type="button"
              class="launcher-button recovery-download"
              disabled={!library.ready() || library.busy() || building() || fetching()}
              onClick={() => void download('system')}
            >
              {fetching()
                ? 'Downloading firmware…'
                : building() && downloadType() === 'system'
                  ? 'Building…'
                  : 'Download recovery image'}
            </button>
            <span>
              {firmware().model} · Firmware {firmware().version}
            </span>
            <Show when={buildError()}>
              <p class="recovery-error" role="alert">
                {buildError()}
              </p>
            </Show>
          </div>
        )}
      </Show>
      <Steps>
        <Step title="Format an SD card as FAT32">
          <FormatGuide />
        </Step>

        <Show when={!direct()}>
          <Step
            title={
              model
                ? 'Choose official ' + model + ' firmware ' + supportedVersions().join(' or ')
                : 'Choose the official Fujifilm firmware'
            }
          >
            <div class="recovery-firmware">
              <Show when={mirrored().length}>
                <div class="recovery-mirror">
                  <select
                    aria-label="Camera firmware"
                    value={mirrorSelection()}
                    disabled={!library.ready() || library.busy() || building()}
                    onChange={(event) => setMirrorSelection(event.currentTarget.value)}
                  >
                    <option value="">Choose a camera</option>
                    <For each={mirrored()}>
                      {(firmware) => (
                        <option value={firmware.id}>
                          {firmware.model} · {firmware.version}
                        </option>
                      )}
                    </For>
                  </select>
                  <button
                    type="button"
                    class="launcher-button"
                    disabled={
                      !mirrorSelection() || !library.ready() || library.busy() || building()
                    }
                    onClick={() => void importMirroredFirmware()}
                  >
                    {fetching() ? 'Downloading firmware…' : 'Download firmware'}
                  </button>
                </div>
              </Show>
              <FirmwarePicker library={library} inputId="recovery-file" disabled={building()} />
              <Show when={error()}>
                <p class="recovery-error" role="alert">
                  {error()}
                </p>
              </Show>
              <Show
                when={model ? cameras()[0] : undefined}
                fallback={<FirmwareDownloads heading="Get from fujifilm.com" rows={cameras()} />}
              >
                {(camera) => <a href={camera().url}>{camera().model} firmware on fujifilm.com ↗</a>}
              </Show>
            </div>
          </Step>
        </Show>
        <Step title="Copy the recovery files onto the SD card" pending={!plan()}>
          <Show
            when={plan()}
            fallback={
              <p class="recovery-dim">Choose a firmware above to build the recovery files.</p>
            }
          >
            {(card) => (
              <>
                <Show when={!direct()}>
                  <button
                    class="launcher-button recovery-download"
                    disabled={building() || library.busy() || !card().canBuild}
                    onClick={() => void download('system')}
                  >
                    {building() && downloadType() === 'system'
                      ? 'Building…'
                      : 'Download full system image'}
                  </button>
                  <Show when={!card().canBuild}>
                    <p class="recovery-error">
                      Recovery files can't be built for the {card().model} yet. Missing:{' '}
                      {card().missing.join(', ')}.
                    </p>
                  </Show>
                  <Show when={buildError()}>
                    <p class="recovery-error" role="alert">
                      {buildError()}
                    </p>
                  </Show>
                </Show>
                <p>
                  Unzip onto the SD card’s top level:{' '}
                  <FileList
                    files={downloadType() === 'green-led' ? card().greenLedFiles : card().files}
                  />
                  .
                </p>
                <p>Insert the SD card into the camera.</p>
              </>
            )}
          </Show>
        </Step>

        <Step title="Unplug the camera from USB" pending={!plan()}></Step>

        <Step title="Boot from the SD card" pending={!plan()}>
          <Show
            when={plan()}
            fallback={
              <p class="recovery-dim">
                Choose a firmware above to see instructions for your camera.
              </p>
            }
          >
            {(result) => (
              <>
                <p>
                  <BatteryCycleIcon />
                  Switch the camera OFF, then remove and reinsert the battery.
                </p>
                {(() => {
                  const keys = (modes: ('sd' | 'firmware_update')[]) => (
                    <Show when={result().sdBootCombination}>
                      {(controls) => <PowerComboKeys controls={controls()} modes={modes} />}
                    </Show>
                  );
                  return (
                    <Show
                      when={downloadType() !== 'green-led' && result().systemStartupLamp}
                      fallback={
                        <>
                          <p>
                            Hold these only while turning the power switch on. Once the switch is in
                            the ON position, release them. The{' '}
                            {downloadType() === 'green-led' ? 'green LED lights' : 'screen lights'}{' '}
                            while the SD card starts:
                          </p>
                          {keys(
                            downloadType() === 'green-led' ? ['sd'] : ['sd', 'firmware_update'],
                          )}
                        </>
                      }
                    >
                      <p>
                        Hold these only while turning the power switch on. Once the switch is in the
                        ON position, release them. The green LED lights while the SD card starts:
                      </p>
                      {keys(['sd'])}
                      <p>Then hold this until the screen lights, which can take a few minutes:</p>
                      {keys(['firmware_update'])}
                    </Show>
                  );
                })()}
                <Show when={!result().sdBootCombination}>
                  <p class="recovery-error">
                    The {result().model}’s SD boot buttons are not in the catalog yet.
                  </p>
                </Show>
                <aside class="recovery-led">
                  <p>
                    If the system image won’t boot, use this image to check your SD card boot
                    instructions. It only turns on the rear green LED. If the light comes on, your
                    camera is booting from the SD card. <BatteryCycleIcon />
                    Switch the camera OFF, then remove the battery.
                  </p>
                  <button
                    class="launcher-button recovery-download recovery-led-download"
                    disabled={building() || library.busy() || !result().greenLedFiles.length}
                    onClick={() => void download('green-led')}
                  >
                    {building() && downloadType() === 'green-led'
                      ? 'Building…'
                      : 'Download green LED image'}
                  </button>
                  <Show when={!result().greenLedFiles.length}>
                    <p class="recovery-error">
                      Green LED bindings are not available for the {result().model} yet.
                    </p>
                  </Show>
                </aside>
              </>
            )}
          </Show>
        </Step>

        <Show when={downloadType() === 'system'}>
          <Step title="Flash the firmware as usual" pending={!plan()}>
            <p>Follow the on-screen firmware update to flash the official .DAT from the SD card.</p>
          </Step>
        </Show>
      </Steps>
    </Show>
  );
}
