import { SegmentedControl } from '@fujimod/emulator-ui/ui/SegmentedControl';
import firmwareVersions from '../../../../catalog/firmware-versions.generated.json';
import { createMemo, createSignal, For, lazy, Loading, Show } from 'solid-js';
import generations from '../../devices/generations.generated.json';
import releaseBodies from '../../devices/release-bodies.generated.json';
import { CameraSession } from '../home/CameraSession';
import { downloadableModels, releaseStatus } from './availability';
import { bodyId } from '../ui/camera-views/specs';
import type { FirmwareLibrary } from '../cameras/firmware-library';
import { SdBootV2Download } from '../home/sd-boot-v2/SdBootV2Download';
import { FeatureIcon } from '../home/FeatureIcon';
import { catalog } from '../home/catalog';
import { manualRoot } from '../docs/manual-routes';
import { cameraProgress } from '../ui/catalog-progress';
import { phases, stepPassed, outcomeLabel, type FirmwareProgress } from '../ui/camera-progress';
import { illustration } from '../ui/cameras';
import '../ui/feature-hover-card.css';
import { bodyFeatures, features } from './features';
import type { Body } from './routes';
import './body.css';

const RecoveryForm = lazy(async () => ({
  default: (await import('../recovery/Page')).RecoveryForm,
}));
const controlFiles = import.meta.glob<string>('../../../../catalog/bodies/*/controls.json', {
  eager: true,
  query: '?url&no-inline',
  import: 'default',
});

const Explorer = lazy(async () => ({
  default: (await import('../ui/camera-views/Explorer')).Explorer,
}));

function Portrait(props: {
  body: Body;
  progress?: FirmwareProgress;
  available: boolean;
  ready: boolean;
  explore: () => void;
}) {
  const { model, width, height, depth } = props.body;
  const generation = generations.flat().find((group) => group.models.includes(model));
  const firmware = firmwareVersions.releases.find((r) => r.product === model);
  const planned = props.progress && releaseBodies.includes(props.progress.firmware_id);
  return (
    <div class="body-portrait">
      <div class="body-identity">
        <h1 class={{ 'long-model': model.length > 6 }}>{model}</h1>
        <button
          type="button"
          class="body-art"
          aria-label={'Explore ' + model + ' controls'}
          aria-controls="controls"
          onClick={props.explore}
        >
          <img src={illustration(model)} alt="" width="348" height="252" />
        </button>
      </div>
      <dl class="body-specs">
        <Show when={generation}>
          <div>
            <dt>Processor</dt>
            <dd>{generation?.name}</dd>
          </div>
        </Show>
        <Show when={firmware || props.progress}>
          <div>
            <dt>Stock firmware</dt>
            <dd>
              <Show when={firmware} fallback={props.progress?.version}>
                {(f) => <a href={f().download_url}>{props.progress?.version ?? f().version} ↗</a>}
              </Show>
            </dd>
          </div>
        </Show>
        <div>
          <dt>Dimensions</dt>
          <dd>
            {width} × {height} × {depth} mm
          </dd>
        </div>
        <div>
          <dt>Status</dt>
          <dd
            class="body-release"
            data-status={props.available ? 'available' : planned ? 'planned' : 'unplanned'}
          >
            <Show when={props.ready}>
              {releaseStatus(props.available, !!planned, props.progress)}
            </Show>
          </dd>
        </div>
      </dl>
    </div>
  );
}

function CameraTools(props: {
  model: string;
  library: FirmwareLibrary;
  controlsRef: (el: HTMLDetailsElement) => void;
}) {
  const { model } = props;
  const controls = controlFiles['../../../../catalog/bodies/' + bodyId(model) + '/controls.json'];
  const firmware = firmwareVersions.releases.some((r) => r.product === model);
  // Only load the drawings and recovery runtime on demand. Keep selections when folded.
  const [explored, setExplored] = createSignal(false);
  const [recovering, setRecovering] = createSignal(false);
  return (
    <div class="body-tools">
      <details
        id="controls"
        ref={props.controlsRef}
        onToggle={(e) => {
          if (e.currentTarget.open) setExplored(true);
        }}
      >
        <summary>Camera controls</summary>
        <Show when={explored()}>
          <Loading>
            <Explorer model={model} />
          </Loading>
        </Show>
      </details>
      <Show when={controls}>
        <a
          class="body-export"
          href={controls}
          download={model.replaceAll(' ', '-') + '-controls.json'}
        >
          Export controls
        </a>
      </Show>
      <Show when={firmware}>
        <details
          id="recovery"
          onToggle={(e) => {
            if (e.currentTarget.open) setRecovering(true);
          }}
        >
          <summary>Recovery image</summary>
          <Show when={recovering()}>
            <div class="recovery">
              <Loading>
                <RecoveryForm model={model} library={props.library} />
              </Loading>
            </div>
          </Show>
        </details>
      </Show>
    </div>
  );
}

function Progress(props: { progress?: FirmwareProgress; featuresHref?: string }) {
  const groups = props.progress ? phases(props.progress) : [];
  return (
    <section class="body-progress">
      <h2 class="section-heading">
        Development progress
        <Show when={props.featuresHref}>
          {(href) => (
            <a class="body-feature-jump" href={href()}>
              Features ↓
            </a>
          )}
        </Show>
      </h2>
      <Show when={groups.length} fallback={<p>No progress recorded yet.</p>}>
        <For each={groups}>
          {(group) => (
            <details style={{ '--phase': 'var(--phase-' + group.id + ')' }}>
              <summary>
                <span>{group.label}</span>
                <progress aria-label={group.label} value={group.passed} max={group.steps.length} />
                <small>
                  {group.passed} / {group.steps.length}
                </small>
              </summary>
              <ul>
                <For each={group.steps}>
                  {(step) => {
                    const mod = step.id.startsWith('mod-build/')
                      ? features.find((f) => f.mod === step.id.slice('mod-build/'.length))
                      : undefined;
                    return (
                      <li class={{ passed: stepPassed(step) }}>
                        <span>{mod ? mod.title + ' builds' : step.label}</span>
                        <small>{outcomeLabel(step)}</small>
                      </li>
                    );
                  }}
                </For>
              </ul>
            </details>
          )}
        </For>
      </Show>
    </section>
  );
}

function EmulatorResults(props: { progress: FirmwareProgress }) {
  const { stock, tracks } = props.progress;
  const tests = tracks
    .flatMap((t) => t.steps)
    .flatMap((step) => {
      if (!step.id.startsWith('stock/')) return [];
      const result = stock[step.id.slice('stock/'.length)];
      if (!result?.total) return [];
      const label =
        step.id === 'stock/sd'
          ? 'SD card'
          : step.id === 'stock/card-slots'
            ? 'SD card slots'
            : step.label;
      return [{ label, ...result }];
    });
  return (
    <Show when={tests.length}>
      <section class="body-tests">
        <h2 class="section-heading">Stock firmware in the emulator</h2>
        <dl>
          <For each={tests}>
            {(test) => (
              <div>
                <dt>{test.label}</dt>
                <dd>
                  {test.passed ?? 0} / {test.total} · {outcomeLabel(test)}
                </dd>
              </div>
            )}
          </For>
        </dl>
      </section>
    </Show>
  );
}
function FeatureList(props: { mods: readonly string[]; progress?: FirmwareProgress }) {
  const [query, setQuery] = createSignal('');
  const list = createMemo(() => bodyFeatures(props.mods, props.progress));
  const [showReleased, setShowReleased] = createSignal(true);
  const included = createMemo(() => list().filter((f) => f.released).length);
  const pending = () => list().length - included();
  const both = () => !!(included() && pending());
  const matches = createMemo(() =>
    list()
      .filter((f) => !both() || f.released === showReleased())
      .filter((f) =>
        (f.title + ' ' + f.summary + ' ' + f.group)
          .toLowerCase()
          .includes(query().trim().toLowerCase()),
      ),
  );
  return (
    <section class="body-features" id="features">
      <div class="body-feature-heading">
        <h2>
          Features{' '}
          <Show when={list().length && (!both() || query().trim())}>
            <small>{matches().length}</small>
          </Show>
        </h2>
        <Show when={both()}>
          <SegmentedControl
            label="Feature status"
            options={[
              { value: true, label: 'In download (' + included() + ')' },
              { value: false, label: 'In development (' + pending() + ')' },
            ]}
            value={showReleased()}
            onSelect={setShowReleased}
          />
        </Show>
        <Show when={list().length > 10}>
          <input
            type="search"
            placeholder="Search features"
            aria-label="Search features"
            value={query()}
            onInput={(e) => setQuery(e.currentTarget.value)}
          />
        </Show>
        <a href={manualRoot}>Manual ›</a>
      </div>
      <Show
        when={matches().length}
        fallback={
          <p>{list().length ? 'No matching features.' : 'No documented Fujimod features yet.'}</p>
        }
      >
        <For each={catalog.groups}>
          {(group) => {
            const rows = () => matches().filter((f) => f.group === group);
            return (
              <Show when={rows().length}>
                <h3 class="section-heading">{group}</h3>
                <div class="body-feature-grid">
                  <For each={rows()}>
                    {(feature) => (
                      <a href={feature.href}>
                        <div>
                          <FeatureIcon name={feature.icon} />
                        </div>
                        <div>
                          <strong>{feature.title}</strong>
                          <Show when={!both() && !feature.released}>
                            <small>In development</small>
                          </Show>
                          <p>{feature.summary}</p>
                        </div>
                      </a>
                    )}
                  </For>
                </div>
              </Show>
            );
          }}
        </For>
      </Show>
    </section>
  );
}

export default function BodyPage(props: { body: Body }) {
  const { model } = props.body;
  const progress = cameraProgress[model];
  let controls!: HTMLDetailsElement;
  function explore() {
    controls.open = true;
    controls.querySelector('summary')?.focus({ preventScroll: true });
    controls.scrollIntoView({ block: 'start' });
  }
  return (
    <CameraSession model={model}>
      {(state, emulator, library) => {
        const available = createMemo(() => downloadableModels(state)?.has(model));
        const release = () =>
          available() ? state.release?.firmwares.find((f) => f.model === model) : undefined;
        return (
          <div class="body-page" data-body={model}>
            <nav aria-label="Breadcrumb" class="body-breadcrumb">
              <a href="/">Fujimod</a>
              <span aria-hidden="true">›</span>
              <a class="all-cameras" href="/#camera-table">
                Cameras
              </a>
              <span aria-hidden="true">›</span>
              <span aria-current="page">{model}</span>
            </nav>
            <div class="body-overview">
              <Portrait
                explore={explore}
                body={props.body}
                progress={progress}
                ready={state.catalogReady}
                available={!!available()}
              />
              <Show when={available()}>
                <SdBootV2Download
                  initialModel={model}
                  release={state.release}
                  catalog={state.catalog.firmwares}
                />
              </Show>
              <Progress
                progress={progress}
                featuresHref={available() ? props.body.path + '#features' : undefined}
              />
              <Show
                when={
                  progress &&
                  state.catalogReady &&
                  !available() &&
                  !state.cameras.some((c) => c.emu && c.firmware.model === model)
                }
              >
                <EmulatorResults progress={progress} />
              </Show>
            </div>
            <CameraTools
              model={model}
              library={library}
              controlsRef={(el) => {
                controls = el;
              }}
            />
            {emulator}
            <FeatureList mods={release()?.mods ?? []} progress={progress} />
          </div>
        );
      }}
    </CameraSession>
  );
}
