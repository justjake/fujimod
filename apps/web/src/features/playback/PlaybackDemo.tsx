import { createSignal, For, onSettled, Show } from 'solid-js';
import { PlaybackEngine } from './engine';
import {
  HINT_SLOTS,
  type GridHeadsMode,
  type GridSpacing,
  type HudStyleMode,
  type KeyCode,
  type LayoutMode,
  type OrderMode,
  type ScreenSizeMode,
  type ThemeMode,
  type ThumbAspect,
  type ThumbInfoMode,
  type UiSnapshot,
} from './types';
import './playback.css';

const LCD_W_IN = (3 * 3) / Math.sqrt(13); // 3.0" 3:2 LCD = 2.496" (63.4 mm) wide
const PPI_STORAGE_KEY = 'fujimod-playback-ppi';

function readStoredPpi(): number {
  if (typeof window === 'undefined') return 96;
  try {
    const saved = Number(window.localStorage.getItem(PPI_STORAGE_KEY));
    if (saved >= 70 && saved <= 190) return Math.round(saved);
  } catch {
    /* ignore storage errors */
  }
  return 96;
}

function writeStoredPpi(ppi: number | null): void {
  if (typeof window === 'undefined') return;
  try {
    if (ppi === null) window.localStorage.removeItem(PPI_STORAGE_KEY);
    else window.localStorage.setItem(PPI_STORAGE_KEY, String(ppi));
  } catch {
    /* ignore storage errors */
  }
}

const LAYOUT_OPTIONS: readonly { readonly v: LayoutMode; readonly label: string }[] = [
  { v: 'tabs', label: 'Top tabs' },
  { v: 'rail', label: 'Side rail' },
  { v: 'film', label: 'Filmstrip' },
];

const THEME_OPTIONS: readonly { readonly v: ThemeMode; readonly label: string }[] = [
  { v: 'fuji', label: 'Fuji dark' },
  { v: 'default', label: 'Focal' },
  { v: 'glass', label: 'Glass' },
];

const HUD_OPTIONS: readonly { readonly v: HudStyleMode; readonly label: string }[] = [
  { v: 'soft', label: 'Soft shadow' },
  { v: 'outline', label: 'Crisp outline' },
  { v: 'pills', label: 'Tight pills' },
  { v: 'scrim', label: 'Gradient scrim' },
];

const SIZE_OPTIONS: readonly { readonly v: ScreenSizeMode; readonly label: string }[] = [
  { v: 'fit', label: 'Fit' },
  { v: 'native', label: '1:1 (720×480)' },
  { v: 'actual', label: 'Actual 3.0″' },
];

const COLS_OPTIONS: readonly { readonly v: number; readonly label: string }[] = [
  { v: 3, label: '3 per row' },
  { v: 4, label: '4 per row' },
  { v: 6, label: '6 per row' },
];

const THUMB_OPTIONS: readonly { readonly v: ThumbAspect; readonly label: string }[] = [
  { v: '3:2', label: '3:2' },
  { v: '1:1', label: 'Square' },
];

const SPACING_OPTIONS: readonly { readonly v: GridSpacing; readonly label: string }[] = [
  { v: 'WIDE', label: 'Wide' },
  { v: 'TIGHT', label: 'Tight' },
  { v: 'NONE', label: 'None' },
];

const INFO_OPTIONS: readonly { readonly v: ThumbInfoMode; readonly label: string }[] = [
  { v: 'ALL', label: 'All' },
  { v: 'MARKS', label: 'Marks only' },
  { v: 'OFF', label: 'Off' },
];

const HEADS_OPTIONS: readonly { readonly v: GridHeadsMode; readonly label: string }[] = [
  { v: 'SESSION', label: 'By session' },
  { v: 'DAY', label: 'By day' },
  { v: 'OFF', label: 'Off' },
];

const ORDER_OPTIONS: readonly { readonly v: OrderMode; readonly label: string }[] = [
  { v: 'BOTTOM', label: 'Bottom' },
  { v: 'TOP', label: 'Top' },
];

export function PlaybackDemo() {
  let boxEl: HTMLDivElement | undefined;
  let screenEl: HTMLDivElement | undefined;
  let eraseHoldTimer: ReturnType<typeof setTimeout> | undefined;
  let eraseLongFired = false;

  const engine = new PlaybackEngine(96, (next) => setSnap(next));
  const [snap, setSnap] = createSignal<UiSnapshot>(engine.snapshot());
  const [scale, setScale] = createSignal(1);

  const updateScale = () => {
    if (!boxEl) return;
    const width = boxEl.clientWidth;
    if (width > 0) setScale(width / 720);
  };

  onSettled(() => {
    const saved = readStoredPpi();
    if (saved !== engine.OPT.cssPpi) {
      engine.setOption('cssPpi', saved);
    }
    if (screenEl) engine.mount(screenEl);
    updateScale();

    let observer: ResizeObserver | undefined;
    if (boxEl && typeof ResizeObserver !== 'undefined') {
      observer = new ResizeObserver(updateScale);
      observer.observe(boxEl);
    }
    return () => {
      observer?.disconnect();
      if (eraseHoldTimer) clearTimeout(eraseHoldTimer);
      engine.unmount();
    };
  });

  const screenClass = () => {
    const o = snap().options;
    const classes = ['pb-screen'];
    if (o.theme === 'fuji') classes.push('theme-fuji');
    if (o.theme === 'glass') classes.push('theme-glass');
    if (o.hudStyle !== 'scrim') classes.push('novig');
    if (o.hudStyle === 'soft') classes.push('hud-soft');
    if (o.hudStyle === 'outline') classes.push('hud-outline');
    if (o.hudStyle === 'pills') classes.push('hud-pills');
    return classes.join(' ');
  };

  const actualSize = () => {
    const w = Math.round(LCD_W_IN * snap().options.cssPpi);
    return { w, h: Math.round((w * 2) / 3) };
  };

  const boxWidth = () => {
    const mode = snap().options.screenSize;
    if (mode === 'actual') return `${actualSize().w}px`;
    if (mode === 'native') return '720px';
    return undefined;
  };

  const pressKey = (k: KeyCode) => {
    engine.press(k);
  };

  const clearEraseHold = () => {
    if (eraseHoldTimer) {
      clearTimeout(eraseHoldTimer);
      eraseHoldTimer = undefined;
    }
  };

  const blurAnd = (event: MouseEvent, fn: () => void) => {
    if (event.currentTarget instanceof HTMLElement) event.currentTarget.blur();
    fn();
  };

  return (
    <>
      <header class="pb-header">
        <h1>Fujimod Playback Demo</h1>
      </header>

      <div class="pb-lockup">
        <div class="pb-screen-col">
          <div class={`pb-bezel${snap().options.screenSize !== 'fit' ? ' sized' : ''}`}>
            <div class="pb-screen-box" ref={(el) => (boxEl = el)} style={{ width: boxWidth() }}>
              <div
                class={screenClass()}
                ref={(el) => (screenEl = el)}
                role="img"
                aria-label="Camera screen"
                style={{ transform: `scale(${scale()})` }}
              />
            </div>
          </div>

          <div class="pb-hint" aria-live="polite">
            <For each={HINT_SLOTS}>
              {([id, keyLabel]) => {
                const label = () => snap().hints[id] ?? '';
                return (
                  <div class={`hs${label() ? '' : ' off'}`} data-h={id}>
                    <kbd>{keyLabel}</kbd>
                    <span>{label()}</span>
                  </div>
                );
              }}
            </For>
          </div>
        </div>

        <div class="pb-controls" role="group" aria-label="Camera controls">
          <div class="ctl-row">
            <div class="dial">
              <div class="dial-face">
                <button
                  type="button"
                  data-k="fl"
                  aria-label="Front dial left"
                  onClick={() => pressKey('fl')}
                >
                  ‹
                </button>
                <button
                  type="button"
                  data-k="fr"
                  aria-label="Front dial right"
                  onClick={() => pressKey('fr')}
                >
                  ›
                </button>
              </div>
              <div class="ctl-label">FRONT DIAL</div>
            </div>
            <div class="dial">
              <button type="button" class="key small" data-k="afl" onClick={() => pressKey('afl')}>
                AF-L
              </button>
              <div class="ctl-label">&nbsp;</div>
            </div>
            <div class="dial">
              <button type="button" class="key small" data-k="ael" onClick={() => pressKey('ael')}>
                AE-L
              </button>
              <div class="ctl-label">&nbsp;</div>
            </div>
          </div>

          <div class="ctl-row" style={{ 'justify-content': 'center' }}>
            <div class="dial">
              <div class="dial-face">
                <button
                  type="button"
                  data-k="rl"
                  aria-label="Rear dial left"
                  onClick={() => pressKey('rl')}
                >
                  ‹
                </button>
                <button
                  type="button"
                  class="push"
                  data-k="rp"
                  aria-label="Rear dial push"
                  onClick={() => pressKey('rp')}
                >
                  PUSH
                </button>
                <button
                  type="button"
                  data-k="rr"
                  aria-label="Rear dial right"
                  onClick={() => pressKey('rr')}
                >
                  ›
                </button>
              </div>
              <div class="ctl-label">REAR DIAL</div>
            </div>
          </div>

          <div class="ctl-row" style={{ 'justify-content': 'center', gap: '28px' }}>
            <button type="button" class="key" data-k="q" onClick={() => pressKey('q')}>
              Q
            </button>
            <button type="button" class="key" data-k="fn" onClick={() => pressKey('fn')}>
              Fn
            </button>
          </div>

          <div class="pad">
            <button
              type="button"
              class="u"
              data-k="up"
              aria-label="Up"
              onClick={() => pressKey('up')}
            >
              ▲
            </button>
            <button
              type="button"
              class="l"
              data-k="left"
              aria-label="Left"
              onClick={() => pressKey('left')}
            >
              ◀
            </button>
            <button type="button" class="ok" data-k="ok" onClick={() => pressKey('ok')}>
              MENU
              <br />
              OK
            </button>
            <button
              type="button"
              class="r"
              data-k="right"
              aria-label="Right"
              onClick={() => pressKey('right')}
            >
              ▶
            </button>
            <button
              type="button"
              class="d"
              data-k="down"
              aria-label="Down"
              onClick={() => pressKey('down')}
            >
              ▼
            </button>
          </div>

          <div class="ctl-row" style={{ 'justify-content': 'center', gap: '22px' }}>
            <button
              type="button"
              class="key"
              data-k="play"
              aria-label="Playback"
              onClick={() => pressKey('play')}
            >
              ▶︎
            </button>
            <button
              type="button"
              class="key red"
              data-k="erase"
              aria-label="Erase"
              onPointerDown={() => {
                eraseLongFired = false;
                clearEraseHold();
                eraseHoldTimer = setTimeout(() => {
                  eraseLongFired = true;
                  pressKey('eraseLong');
                }, 550);
              }}
              onPointerUp={clearEraseHold}
              onPointerLeave={clearEraseHold}
              onPointerCancel={clearEraseHold}
              onContextMenu={(e) => e.preventDefault()}
              onClick={() => {
                if (eraseLongFired) {
                  eraseLongFired = false;
                  return;
                }
                pressKey('erase');
              }}
            >
              ERASE
            </button>
            <button type="button" class="key" data-k="back" onClick={() => pressKey('back')}>
              DISP
              <br />
              BACK
            </button>
          </div>
        </div>
      </div>

      <div class="pb-opts">
        <section class="opt-card">
          <div class="opt-head">
            <h2>Display</h2>
            <span>Demo appearance</span>
          </div>

          <div class="opt-row">
            <span class="lbl">Layout</span>
            <span class="seg">
              <For each={LAYOUT_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.layout === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('layout', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class={`opt-row${snap().options.layout === 'film' ? ' dim' : ''}`}>
            <label class="lbl" for="pb-rail-hide">
              {snap().options.layout === 'rail' ? 'Auto-hide rail' : 'Auto-hide tabs'}
            </label>
            <input
              id="pb-rail-hide"
              type="checkbox"
              class="switch"
              checked={snap().options.railHide}
              disabled={snap().options.layout === 'film'}
              onChange={(e) => engine.setOption('railHide', e.currentTarget.checked)}
            />
          </div>

          <div class="opt-row">
            <span class="lbl">Theme</span>
            <span class="seg">
              <For each={THEME_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.theme === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('theme', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Photo HUD</span>
            <span class="seg">
              <For each={HUD_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.hudStyle === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setOption('hudStyle', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row last">
            <span class="lbl">Screen size</span>
            <span class="seg">
              <For each={SIZE_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().options.screenSize === item.v ? 'true' : 'false'}
                    onClick={(e) =>
                      blurAnd(e, () => {
                        engine.setOption('screenSize', item.v);
                        requestAnimationFrame(updateScale);
                      })
                    }
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <Show when={snap().options.screenSize === 'actual'}>
            <div class="cal">
              <div class="cal-top">
                <span style={{ color: 'var(--pb-fg)' }}>3.0″ LCD · 63.4 × 42.3 mm</span>
                <span>
                  {actualSize().w}×{actualSize().h} px · {snap().options.cssPpi} CSS ppi
                </span>
              </div>
              <div class="cal-ctrl">
                <input
                  type="range"
                  min="70"
                  max="190"
                  step="1"
                  value={snap().options.cssPpi}
                  aria-label="Calibrate physical screen size (CSS PPI)"
                  onInput={(e) => {
                    const ppi = Number(e.currentTarget.value) || 96;
                    writeStoredPpi(ppi);
                    engine.setOption('cssPpi', ppi);
                    requestAnimationFrame(updateScale);
                  }}
                />
                <button
                  type="button"
                  class="mini"
                  onClick={(e) =>
                    blurAnd(e, () => {
                      writeStoredPpi(null);
                      engine.setOption('cssPpi', 96);
                      requestAnimationFrame(updateScale);
                    })
                  }
                >
                  Reset 96
                </button>
              </div>
              <span style={{ 'font-size': '11.5px', color: '#8e8c87' }}>
                Browsers hide true monitor DPI — slide to match 63.4 mm (or hold your camera up to
                the screen).
              </span>
            </div>
          </Show>
        </section>

        <section class="opt-card">
          <div class="opt-head">
            <h2>Grid layout</h2>
            <span>Synced with Menu → GRID</span>
          </div>

          <div class="opt-row">
            <span class="lbl">Grid size</span>
            <span class="seg">
              <For each={COLS_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.cols === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('cols', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Thumbnails</span>
            <span class="seg">
              <For each={THUMB_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.thumb === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('thumb', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Spacing</span>
            <span class="seg">
              <For each={SPACING_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.spacing === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('spacing', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Thumb info</span>
            <span class="seg">
              <For each={INFO_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.info === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('info', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Divide grid</span>
            <span class="seg">
              <For each={HEADS_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.heads === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('heads', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>

          <div class="opt-row">
            <span class="lbl">Newest</span>
            <span class="seg">
              <For each={ORDER_OPTIONS}>
                {(item) => (
                  <button
                    type="button"
                    aria-pressed={snap().settings.order === item.v ? 'true' : 'false'}
                    onClick={(e) => blurAnd(e, () => engine.setGridSetting('order', item.v))}
                  >
                    {item.label}
                  </button>
                )}
              </For>
            </span>
          </div>
        </section>
      </div>

      <div class="pb-notes">
        <section>
          <h2>Things to try</h2>
          <ol>
            <li>
              Press <kbd>▲</kbd> on a stack to step frames in the strip (<kbd>▼</kbd> closes), or{' '}
              <kbd>OK</kbd> for the full group grid.
            </li>
            <li>
              <kbd>DISP/BACK</kbd> cycles Standard → Clean → Histogram/Info (<kbd>OK</kbd> switches{' '}
              <em>RECIPE / CAMERA / FILE</em>).
            </li>
            <li>
              <kbd>AE-L</kbd> picks and <kbd>ERASE</kbd> soft-rejects (press again to undo). First
              press on a collapsed stack opens it first.
            </li>
            <li>
              <kbd>Q</kbd> opens quick actions. Turn the front dial (<kbd>,</kbd> <kbd>.</kbd>) or
              tap <em>FRAME / GROUP</em> to switch scopes, reject unpicked frames, or save a recipe
              to <kbd>C1–C7</kbd>.
            </li>
            <li>
              <kbd>AF-L</kbd> compares frames side-by-side (up to 8× zoom with linked pan; front
              dial swaps frames).
            </li>
            <li>
              <kbd>Fn</kbd> toggles stacked vs. flat view; inside a group, it sets the cover key
              frame.
            </li>
            <li>
              Rear dial left (<kbd>[</kbd>) opens the Library (3 · 4 · 6 · 9 per row). Front dial (
              <kbd>,</kbd> <kbd>.</kbd>) switches All, Picks, Calendar, and Menu.
            </li>
            <li>
              Hold <kbd>ERASE</kbd> (or long-press) for the erase menu and <em>ERASE REJECTS</em>{' '}
              review grid.
            </li>
          </ol>
        </section>

        <section>
          <h2>Keyboard</h2>
          <table>
            <tbody>
              <tr>
                <td>Arrow keys</td>
                <td>Selector ▲ ▼ ◀ ▶</td>
              </tr>
              <tr>
                <td>Enter</td>
                <td>MENU/OK</td>
              </tr>
              <tr>
                <td>Esc or Backspace</td>
                <td>DISP/BACK</td>
              </tr>
              <tr>
                <td>[ and ] · R</td>
                <td>Rear dial left / right · push</td>
              </tr>
              <tr>
                <td>, and .</td>
                <td>Front dial left / right</td>
              </tr>
              <tr>
                <td>Q · F · A · S</td>
                <td>Q · Fn · AE-L (pick) · AF-L (compare)</td>
              </tr>
              <tr>
                <td>Delete or X · P</td>
                <td>ERASE · Playback</td>
              </tr>
              <tr>
                <td>Shift+X or hold X</td>
                <td>Hold ERASE: erase menu</td>
              </tr>
            </tbody>
          </table>

          <h2>Touch</h2>
          <table>
            <tbody>
              <tr>
                <td>Swipe ◀ ▶</td>
                <td>Next / previous photo</td>
              </tr>
              <tr>
                <td>Swipe ▲ ▼</td>
                <td>Open / close group strip · scroll lists</td>
              </tr>
              <tr>
                <td>Tap</td>
                <td>Toggle overlay · open item · dismiss panel</td>
              </tr>
              <tr>
                <td>Double tap</td>
                <td>Zoom to spot · back to fit</td>
              </tr>
              <tr>
                <td>Long press</td>
                <td>Erase menu</td>
              </tr>
              <tr>
                <td>Pinch</td>
                <td>Zoom in / out · pinch in for library &amp; grid size</td>
              </tr>
              <tr>
                <td>Drag (zoomed)</td>
                <td>Pan (linked in compare)</td>
              </tr>
            </tbody>
          </table>
        </section>
      </div>

      <button
        type="button"
        class="pb-reset"
        onClick={(e) =>
          blurAnd(e, () => {
            engine.reset();
            requestAnimationFrame(updateScale);
          })
        }
      >
        Reset demo
      </button>

      <p class="pb-legal">
        Single photos from Unsplash via Lorem Picsum (Unsplash license): Go Wild, Danka &amp; Peter,
        Romain Briaux, Radio Pink, Isaak Dury, Johnny Lam, Gozha Net, Paul Jarvis, Linh Nguyen,
        Margaret Barley, Kenneth Thewissen, müllermarc and Alexander Shustov. Bursts and the
        interval are real sequences from Flickr: “Pebble splash sequence” and “Saltdean Sunset
        sequence” by Elsie esq. (CC BY 2.0), “River otter dive sequence” by Yellowstone National
        Park (public domain), “Sammie ollie sequence” by milesgehm (CC BY 2.0) and “Buddy the
        Labrador goes dock diving” by pmarkham (CC BY-NC 2.0); cropped to 3:2. Brackets are one
        photo with exposure or film changes. Picks, rejects and cover frames would be kept in
        FUJIMOD/ on the card, never inside the image files.
      </p>
    </>
  );
}
