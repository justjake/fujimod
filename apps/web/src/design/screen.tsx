import { For, Show, createSignal, onSettled } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { ACCENT, FINE, GLASS, NOTE } from './materials';
import './design.css';

/** The camera's screen, in its own pixels. */
export const SCREEN = { width: 720, height: 480 } as const;

/** The X70's screen is 3.0 inches across its diagonal at 3:2: 2.50 by 1.66
 * inches, 288 camera pixels to the inch. */
const SCREEN_INCHES = (3 * 3) / Math.sqrt(13);

const CALIBRATION_KEY = 'fujimod-design-css-px-per-inch';

/** CSS pixels per physical inch on this display. Browsers do not report it,
 * so it starts from the usual figure for the kind of display (an iPhone's
 * 460-ppi panel at 3 device pixels per CSS pixel is 153; an iPad's 264 at 2
 * is 132; a Mac laptop's is near 113) and the viewer can calibrate it. */
function estimatePxPerInch(): number {
  if (typeof window === 'undefined') return 113;
  try {
    const saved = Number(window.localStorage.getItem(CALIBRATION_KEY));
    if (saved > 0) return saved;
  } catch {
    /* No storage: use the estimate. */
  }
  const touch = window.matchMedia('(pointer: coarse)').matches;
  if (touch && Math.min(window.screen.width, window.screen.height) < 500) return 153;
  if (touch) return 132;
  return 113;
}

/** Whether prototype screens are drawn at the camera screen's physical size. */
export const [actualSize, setActualSize] = createSignal(false);

const [pxPerInchValue, setPxPerInchValue] = createSignal(113);
/** This display's CSS pixels per inch. */
export const pxPerInch = pxPerInchValue;

/** Calibrates the display's CSS pixels per inch, remembered on this device. */
export function setPxPerInch(value: number) {
  setPxPerInchValue(value);
  try {
    window.localStorage.setItem(CALIBRATION_KEY, String(value));
  } catch {
    /* No storage: the calibration lasts for this visit. */
  }
}

/** Loads this device's calibration; called once a page is in the browser. */
export function loadCalibration() {
  setPxPerInchValue(estimatePxPerInch());
}

/** A camera screen at its own size, scaled down to fit a narrow page, or up
 * to fill its box with `grow`; with ACTUAL SIZE on, at the camera screen's
 * physical size. */
export function Fit(props: { grow?: boolean; children: JSX.Element }) {
  const actualWidth = () => SCREEN_INCHES * pxPerInch();
  // tan(atan2(a, b)) gives a unitless a / b even without CSS typed division.
  const transform = `scale(tan(atan2(100cqw, ${SCREEN.width}px)))`;
  return (
    <div
      class="relative overflow-hidden"
      style={{
        'container-type': 'inline-size',
        width: actualSize() ? `${actualWidth()}px` : '100%',
        'max-width': actualSize() || props.grow ? undefined : `${SCREEN.width}px`,
        'aspect-ratio': `${SCREEN.width} / ${SCREEN.height}`,
        'margin-left': actualSize() ? `calc(50% - ${actualWidth() / 2}px)` : undefined,
      }}
    >
      <div
        class="absolute top-0 left-0 origin-top-left"
        style={{ transform, width: `${SCREEN.width}px` }}
      >
        {props.children}
      </div>
    </div>
  );
}

/** The camera's keys a prototype answers. */
export type CameraKey =
  | 'left'
  | 'right'
  | 'up'
  | 'down'
  | 'ok'
  | 'back'
  | 'dial-'
  | 'dial+'
  | 'q'
  | 'fn'
  | 'play';

/** The four-way pad's keys, which every prototype answers. */
export type PadKey = 'up' | 'down' | 'left' | 'right' | 'ok';

/** One key beside the pad: its label, the key a tap sends and, for a key
 * with a held meaning, the key a hold sends. */
export interface KeyButton<K extends string> {
  label: string;
  key: K;
  hold?: K;
}

/** The keys beside the pad for the design prototypes. */
export const PROTOTYPE_KEYS: readonly KeyButton<CameraKey>[] = [
  { label: 'DIAL −', key: 'dial-' },
  { label: 'DIAL +', key: 'dial+' },
  { label: 'Q', key: 'q' },
  { label: 'Fn', key: 'fn' },
  { label: 'PLAY ▶', key: 'play' },
  { label: 'BACK', key: 'back' },
];

const HOLD_MS = 600;

/* Keys are pressed, not read: a press never selects their text, opens the
   press-and-hold callout, or waits to see if a second tap zooms the page. */
const PRESSED_NOT_READ: JSX.CSSProperties = {
  '-webkit-user-select': 'none',
  'user-select': 'none',
  '-webkit-touch-callout': 'none',
  'touch-action': 'manipulation',
};

/** The camera's keys on screen, under a prototype, for touch: the pad, and
 * the keys beside it. A key with a held meaning sends it after a hold. */
export function CameraKeys<K extends string>(props: {
  /** Receives the pad's keys too, so K includes them. */
  send: (key: PadKey extends K ? K : never) => void;
  keys: readonly KeyButton<NoInfer<K>>[];
  columns?: number;
}) {
  const send = (key: K) => props.send(key as PadKey extends K ? K : never);
  const button = (entry: KeyButton<K>) => {
    let timer: ReturnType<typeof setTimeout> | undefined;
    let held = false;
    return (
      <button
        type="button"
        class="flex h-[52px] min-w-[52px] items-center justify-center rounded-[14px] bg-[#2c2c2e] px-[10px] text-[17px] font-semibold whitespace-nowrap text-white active:bg-[#48484a] max-sm:h-[46px] max-sm:min-w-[44px] max-sm:overflow-hidden max-sm:rounded-[12px] max-sm:px-[2px] max-sm:text-center max-sm:text-[14px] max-sm:leading-[1.05] max-sm:whitespace-normal"
        style={PRESSED_NOT_READ}
        aria-label={entry.label}
        onContextMenu={(event) => event.preventDefault()}
        onPointerDown={() => {
          held = false;
          const hold = entry.hold;
          if (!hold) return;
          timer = setTimeout(() => {
            held = true;
            send(hold);
          }, HOLD_MS);
        }}
        onPointerUp={() => clearTimeout(timer)}
        onPointerCancel={() => clearTimeout(timer)}
        onPointerLeave={() => clearTimeout(timer)}
        onClick={() => {
          if (!held) send(entry.key);
        }}
      >
        {entry.label}
      </button>
    );
  };
  const pad = [
    null,
    { label: '▲', key: 'up' },
    null,
    { label: '◀', key: 'left' },
    { label: 'OK', key: 'ok' },
    { label: '▶', key: 'right' },
    null,
    { label: '▼', key: 'down' },
    null,
  ] satisfies (KeyButton<PadKey> | null)[] as (KeyButton<K> | null)[];
  return (
    /* As on the camera's back: the pad on the right, under the thumb, and
       the other keys beside it, so one hand reaches every key. */
    <div
      class="mt-[12px] flex max-w-[720px] items-center justify-between gap-[14px] max-sm:gap-[8px]"
      style={PRESSED_NOT_READ}
    >
      <div
        class="grid min-w-0 flex-1 gap-[6px] max-sm:gap-[5px] sm:flex-none"
        style={{ 'grid-template-columns': `repeat(${props.columns ?? 2}, minmax(0, 1fr))` }}
      >
        <For each={props.keys}>{(entry) => button(entry)}</For>
      </div>
      <div class="grid flex-none grid-cols-3 gap-[6px] max-sm:gap-[5px]">
        <For each={pad}>{(entry) => (entry ? button(entry) : <span />)}</For>
      </div>
    </div>
  );
}

/** A key hint over the picture: the key's glyph on a white plate, and what it does. */
export function KeyHint(props: {
  glyph: string;
  label?: string;
  tap?: () => void;
  accent?: boolean;
}) {
  return (
    <button
      type="button"
      class="flex h-[34px] items-center gap-[7px] rounded-[12px] px-[6px] whitespace-nowrap"
      style={{ ...GLASS, ...(props.accent ? { background: ACCENT } : {}) }}
      onClick={(e) => {
        e.stopPropagation();
        props.tap?.();
      }}
    >
      <span
        class={`flex h-[24px] min-w-[24px] items-center justify-center rounded-[6px] bg-white px-[4px] font-bold text-black ${FINE}`}
      >
        {props.glyph}
      </span>
      <Show when={props.label}>
        <span class={`pr-[3px] font-medium tracking-[0.05em] ${NOTE}`}>{props.label}</span>
      </Show>
    </button>
  );
}

/** A glass card over the picture: names, values and notes, and fly-out bodies. */
export function Card(props: { class?: string; style?: JSX.CSSProperties; children: JSX.Element }) {
  return (
    <div
      class={`rounded-[12px] font-semibold ${props.class ?? ''}`}
      style={{ ...GLASS, ...props.style }}
    >
      {props.children}
    </div>
  );
}

/** A prototype's review states: each under its title, linkable by its id. */
export function States<T>(props: {
  title: string;
  states: { id: string; title: string; state: T }[];
  render: (state: T) => JSX.Element;
}) {
  return (
    <>
      <h2 class="mt-[40px] text-[22px] font-semibold">{props.title}</h2>
      <For each={props.states}>
        {(entry) => (
          <section id={entry.id} class="mt-[28px]">
            <h3 class="mb-[10px] text-[17px] font-semibold">{entry.title}</h3>
            <Lazy>
              <Fit>
                <CameraScreen>{props.render(entry.state)}</CameraScreen>
              </Fit>
            </Lazy>
          </section>
        )}
      </For>
    </>
  );
}

/** The camera's 720 by 480 screen. The chosen look's materials apply inside it. */
export function CameraScreen(props: { style?: JSX.CSSProperties; children: JSX.Element }) {
  return (
    <div
      class="fm-screen relative h-[480px] w-[720px] overflow-hidden bg-black font-sans text-white select-none"
      style={props.style}
    >
      {props.children}
    </div>
  );
}

/** Builds its children while they are near the viewport and drops them once they are far
 * from it, holding a screen's space meanwhile: a page of many screens keeps only the few in
 * view alive. A screen scrolled away and back starts again from its opening state. */
function Lazy(props: { children: JSX.Element }) {
  const [shown, setShown] = createSignal(false);
  let box: HTMLDivElement | undefined;
  onSettled(() => {
    if (!box) return;
    const observer = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) setShown(entry.isIntersecting);
      },
      { rootMargin: '900px 0px' },
    );
    observer.observe(box);
    return () => observer.disconnect();
  });
  return (
    <div ref={(element) => (box = element)} style={{ 'aspect-ratio': '3 / 2' }}>
      <Show when={shown()}>{props.children}</Show>
    </div>
  );
}
