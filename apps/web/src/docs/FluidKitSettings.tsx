import { createContext, createSignal, onSettled } from 'solid-js';
import type { JSX } from '@solidjs/web';
import type { FluidKitMaterialSettings } from './FocalUIPreview';

export type FluidKitDensity = 'auto' | '1' | '2' | '3';

const SETTINGS_KEY = 'fluid-kit-material-settings';
const DENSITY_KEY = 'fluid-kit-preview-density';

export type FluidKitSettingsController = {
  material: () => FluidKitMaterialSettings | undefined;
  density: () => FluidKitDensity;
  updateMaterial: (material: FluidKitMaterialSettings) => void;
  updateDensity: (density: FluidKitDensity) => void;
  reset: () => void;
};

export const FluidKitSettingsContext = createContext<FluidKitSettingsController | null>(null);

export function FluidKitSettingsScope(props: { children: JSX.Element }) {
  const controller = createFluidKitSettings();
  return (
    <FluidKitSettingsContext value={controller}>
      <FluidKitSettings controller={controller} />
      {props.children}
    </FluidKitSettingsContext>
  );
}

const DEFAULT_MATERIAL: FluidKitMaterialSettings = {
  look: 'glass',
  quality: 1,
  effects: true,
  backdrop: true,
};

export function defaultFluidKitMaterial(): FluidKitMaterialSettings {
  return { ...DEFAULT_MATERIAL };
}

function validMaterial(value: unknown): value is FluidKitMaterialSettings {
  return (
    typeof value === 'object' &&
    value !== null &&
    'look' in value &&
    (value.look === 'glass' || value.look === 'fujimod') &&
    'quality' in value &&
    typeof value.quality === 'number' &&
    value.quality >= 0 &&
    value.quality <= 1 &&
    'effects' in value &&
    typeof value.effects === 'boolean' &&
    'backdrop' in value &&
    typeof value.backdrop === 'boolean' &&
    (!('merge' in value) ||
      (typeof value.merge === 'number' && value.merge >= 0 && value.merge <= 56))
  );
}

function applyDensityToHost(density: FluidKitDensity) {
  const url = new URL(window.location.href);
  if (density === 'auto') url.searchParams.delete('density');
  else url.searchParams.set('density', density);
  window.history.replaceState(window.history.state, '', url);
  window.dispatchEvent(new Event('focal-density-change'));
}

export function createFluidKitSettings(): FluidKitSettingsController {
  const [material, setMaterial] = createSignal<FluidKitMaterialSettings>();
  const [density, setDensity] = createSignal<FluidKitDensity>('auto');
  const updateMaterial = (next: FluidKitMaterialSettings) => {
    setMaterial(next);
    try {
      window.localStorage.setItem(SETTINGS_KEY, JSON.stringify(next));
    } catch {
      /* The selection still applies for this page visit. */
    }
  };
  const updateDensity = (next: FluidKitDensity) => {
    setDensity(next);
    try {
      window.localStorage.setItem(DENSITY_KEY, next);
    } catch {
      /* The selection still applies for this page visit. */
    }
    applyDensityToHost(next);
  };
  const reset = () => {
    try {
      window.localStorage.removeItem(SETTINGS_KEY);
      window.localStorage.removeItem(DENSITY_KEY);
    } catch {
      /* The page reload still applies the reset in this visit. */
    }
    setMaterial(undefined);
    setDensity('auto');
    applyDensityToHost('auto');
    window.location.reload();
  };
  onSettled(() => {
    let configuredDensity: FluidKitDensity = 'auto';
    try {
      const savedMaterial = window.localStorage.getItem(SETTINGS_KEY);
      if (savedMaterial) {
        const parsed: unknown = JSON.parse(savedMaterial);
        if (validMaterial(parsed)) setMaterial(parsed);
      }
      const queryDensity = new URL(window.location.href).searchParams.get('density');
      const savedDensity = window.localStorage.getItem(DENSITY_KEY);
      configuredDensity =
        queryDensity === '1' || queryDensity === '2' || queryDensity === '3'
          ? queryDensity
          : savedDensity === '1' || savedDensity === '2' || savedDensity === '3'
            ? savedDensity
            : 'auto';
    } catch {
      /* Use example defaults and automatic resolution when storage is unavailable. */
    }
    setDensity(configuredDensity);
    applyDensityToHost(configuredDensity);
  });
  return { material, density, updateMaterial, updateDensity, reset };
}

export function FluidKitSettings(props: { controller: FluidKitSettingsController }) {
  let panel!: HTMLDetailsElement;
  onSettled(() => {
    if (typeof window.matchMedia !== 'function') {
      panel.open = true;
      return;
    }
    const compact = window.matchMedia('(max-width: 700px)');
    const update = () => {
      panel.open = !compact.matches;
    };
    update();
    compact.addEventListener('change', update);
    return () => compact.removeEventListener('change', update);
  });
  return (
    <details
      class="fluid-kit-settings"
      ref={(element) => {
        panel = element;
      }}
    >
      <summary>Fluid Kit settings</summary>
      <div class="fluid-kit-settings-fields">
        <label>
          Material
          <select
            aria-label="Material"
            value={props.controller.material()?.look ?? DEFAULT_MATERIAL.look}
            onChange={(event) =>
              props.controller.updateMaterial({
                ...(props.controller.material() ?? defaultFluidKitMaterial()),
                look: event.currentTarget.value as FluidKitMaterialSettings['look'],
              })
            }
          >
            <option value="glass">Glass</option>
            <option value="fujimod">FujiMod</option>
          </select>
        </label>
        <label>
          Quality
          <input
            aria-label="Quality"
            type="range"
            min="0"
            max="1"
            step="0.05"
            value={props.controller.material()?.quality ?? DEFAULT_MATERIAL.quality}
            onInput={(event) =>
              props.controller.updateMaterial({
                ...(props.controller.material() ?? defaultFluidKitMaterial()),
                quality: Number(event.currentTarget.value),
              })
            }
          />
          <output>
            {(props.controller.material()?.quality ?? DEFAULT_MATERIAL.quality).toFixed(2)}
          </output>
        </label>
        <div class="fluid-kit-settings-choice" role="group" aria-label="Effects">
          <span>Effects</span>
          <button
            type="button"
            aria-pressed={
              (props.controller.material()?.effects ?? DEFAULT_MATERIAL.effects) ? 'true' : 'false'
            }
            onClick={() =>
              props.controller.updateMaterial({
                ...(props.controller.material() ?? defaultFluidKitMaterial()),
                effects: !(props.controller.material()?.effects ?? DEFAULT_MATERIAL.effects),
              })
            }
          >
            {(props.controller.material()?.effects ?? DEFAULT_MATERIAL.effects) ? 'On' : 'Off'}
          </button>
        </div>
        <div class="fluid-kit-settings-choice" role="group" aria-label="Backdrop filter">
          <span>Backdrop filter</span>
          <button
            type="button"
            aria-pressed={
              (props.controller.material()?.backdrop ?? DEFAULT_MATERIAL.backdrop)
                ? 'true'
                : 'false'
            }
            onClick={() =>
              props.controller.updateMaterial({
                ...(props.controller.material() ?? defaultFluidKitMaterial()),
                backdrop: !(props.controller.material()?.backdrop ?? DEFAULT_MATERIAL.backdrop),
              })
            }
          >
            {(props.controller.material()?.backdrop ?? DEFAULT_MATERIAL.backdrop) ? 'On' : 'Off'}
          </button>
        </div>
        <label>
          Resolution
          <select
            aria-label="Resolution"
            value={props.controller.density()}
            onChange={(event) =>
              props.controller.updateDensity(event.currentTarget.value as FluidKitDensity)
            }
          >
            <option value="auto">Auto</option>
            <option value="1">1×</option>
            <option value="2">2×</option>
            <option value="3">3×</option>
          </select>
        </label>
        <label class="fluid-kit-settings-merge">
          Merge distance
          <input
            aria-label="Merge distance"
            type="range"
            min="0"
            max="56"
            step="1"
            value={props.controller.material()?.merge ?? 18}
            aria-valuetext={
              props.controller.material()?.merge === undefined
                ? 'Example default'
                : `${props.controller.material()?.merge}`
            }
            onInput={(event) =>
              props.controller.updateMaterial({
                ...(props.controller.material() ?? defaultFluidKitMaterial()),
                merge: Number(event.currentTarget.value),
              })
            }
          />
          <span>
            {props.controller.material()?.merge === undefined
              ? 'Example default'
              : props.controller.material()?.merge}
          </span>
          <button
            type="button"
            disabled={props.controller.material()?.merge === undefined}
            onClick={() => {
              const { merge: _merge, ...next } =
                props.controller.material() ?? defaultFluidKitMaterial();
              props.controller.updateMaterial(next);
            }}
          >
            Example default
          </button>
        </label>
        <button type="button" onClick={props.controller.reset}>
          Use example defaults
        </button>
      </div>
    </details>
  );
}
