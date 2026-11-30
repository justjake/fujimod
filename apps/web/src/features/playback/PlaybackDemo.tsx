import { createSignal, For, onSettled, Show } from 'solid-js';
import { PlaybackEngine } from './engine';
import { followTour, hintSlotKey, TOUR_STEPS, type TourStepId } from './tour';
import {
  HINT_SLOTS,
  type GridHeadsMode,
  type GridSpacing,
  type HintSlotId,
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
  let hintEraseHoldTimer: ReturnType<typeof setTimeout> | undefined;
  let hintEraseLongFired = false;
  let pulseTimer: ReturnType<typeof setTimeout> | undefined;
  let tourSeqTimers: ReturnType<typeof setTimeout>[] = [];
  let tourCleanup: (() => void) | null = null;
  let tourActive: TourStepId | null = null;

  const [tourOpen, setTourOpen] = createSignal(true);
  const [tourIdx, setTourIdx] = createSignal(0);
  const [tourPlaying, setTourPlaying] = createSignal(false);
  const [tourCaption, setTourCaption] = createSignal<string | null>(null);
  const [doneIds, setDoneIds] = createSignal<readonly TourStepId[]>([]);
  const [pulsedKey, setPulsedKey] = createSignal<KeyCode | null>(null);

  const stopTourPlayback = () => {
    for (const timer of tourSeqTimers) clearTimeout(timer);
    tourSeqTimers = [];
    if (tourCleanup) {
      const fn = tourCleanup;
      tourCleanup = null;
      fn();
    }
    setTourPlaying(false);
    setTourCaption(null);
  };

  const syncTourProgress = (prevSnap: UiSnapshot, next: UiSnapshot) => {
    const prev = doneIds();
    const newlyDone: TourStepId[] = [];
    for (const step of TOUR_STEPS) {
      if (!prev.includes(step.id) && step.done(next)) {
        newlyDone.push(step.id);
      }
    }
    const done = newlyDone.length ? [...prev, ...newlyDone] : prev;
    if (newlyDone.length) setDoneIds(done);
    // A "Show me" run drives the keys itself; the bar stays on its step.
    if (tourPlaying()) return;
    const followed = followTour(prevSnap, next, { idx: tourIdx(), active: tourActive }, done);
    tourActive = followed.active;
    if (followed.idx !== tourIdx()) setTourIdx(followed.idx);
  };

  const engine = new PlaybackEngine(96, (next) => {
    const prevSnap = snap();
    setSnap(next);
    syncTourProgress(prevSnap, next);
  });
  const [snap, setSnap] = createSignal<UiSnapshot>(engine.snapshot());
  const [scale, setScale] = createSignal(1);

  const updateScale = () => {
    if (!boxEl) return;
    const width = boxEl.clientWidth;
    if (width > 0) setScale(width / 720);
  };

  const pulseButton = (k: KeyCode) => {
    const visualKey: KeyCode = k === 'eraseLong' ? 'erase' : k;
    setPulsedKey(visualKey);
    if (pulseTimer) clearTimeout(pulseTimer);
    pulseTimer = setTimeout(() => {
      pulseTimer = undefined;
      setPulsedKey(null);
    }, 360);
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
      if (hintEraseHoldTimer) clearTimeout(hintEraseHoldTimer);
      if (pulseTimer) clearTimeout(pulseTimer);
      stopTourPlayback();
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

  const pressKey = (k: KeyCode, withPulse = false, fromTour = false) => {
    if (!fromTour && tourPlaying()) stopTourPlayback();
    if (withPulse) pulseButton(k);
    engine.press(k);
  };

  const clearEraseHold = () => {
    if (eraseHoldTimer) {
      clearTimeout(eraseHoldTimer);
      eraseHoldTimer = undefined;
    }
  };

  const clearHintEraseHold = () => {
    if (hintEraseHoldTimer) {
      clearTimeout(hintEraseHoldTimer);
      hintEraseHoldTimer = undefined;
    }
  };

  const blurAnd = (event: MouseEvent, fn: () => void) => {
    if (event.currentTarget instanceof HTMLElement) event.currentTarget.blur();
    fn();
  };

  const currentStep = () => TOUR_STEPS[tourIdx()] ?? TOUR_STEPS[0];
  const allTourDone = () => doneIds().length >= TOUR_STEPS.length;
  const currentStepDone = () => doneIds().includes(currentStep().id);

  const ctlClass = (base: string, k: KeyCode) => {
    const parts = [base];
    if (pulsedKey() === k) parts.push('is-pulsed');
    if (
      tourOpen() &&
      !tourPlaying() &&
      !allTourDone() &&
      currentStep().targets(snap()).includes(k)
    ) {
      parts.push('tour-target');
    }
    return parts.filter(Boolean).join(' ');
  };

  const stepTour = (delta: number) => {
    stopTourPlayback();
    const idx = (tourIdx() + delta + TOUR_STEPS.length) % TOUR_STEPS.length;
    const step = TOUR_STEPS[idx];
    tourActive = step && step.done(snap()) ? step.id : null;
    setTourIdx(idx);
  };

  const runTourDemo = (id: TourStepId) => {
    if (tourPlaying()) {
      stopTourPlayback();
      return;
    }
    stopTourPlayback();
    setTourPlaying(true);

    const TOUR_PACE = 1.5;
    let t = 0;
    const step = (delayMs: number, fn: () => void) => {
      t += Math.round(delayMs * TOUR_PACE);
      const handle = setTimeout(fn, t);
      tourSeqTimers.push(handle);
    };
    const key = (delayMs: number, k: KeyCode, caption?: string) => {
      step(delayMs, () => {
        if (caption) setTourCaption(caption);
        pressKey(k, true, true);
      });
    };
    const finish = (delayMs: number) => {
      step(delayMs, () => {
        tourSeqTimers = [];
        tourCleanup = null;
        setTourPlaying(false);
        setTourCaption(null);
      });
    };

    const startPhoto = engine.st.photo;
    const restoreStart = () => engine.focusPhoto(startPhoto);
    const ensureSingle = () => {
      if (engine.st.view !== 'single' || engine.st.disp !== 0 || engine.st.inGroup) {
        engine.focusPhoto(engine.st.photo);
      }
    };
    const scrollSteps = (delta: number, caption?: string) => {
      const count = Math.abs(delta);
      if (!count) return;
      const dir: KeyCode = delta > 0 ? 'right' : 'left';
      const perStep = count <= 2 ? 420 : count <= 4 ? 320 : 240;
      for (let i = 0; i < count; i++) {
        key(i === 0 ? 480 : perStep, dir, i === 0 ? caption : undefined);
      }
    };
    const scrollToScene = (prefix: string, caption: string) => {
      ensureSingle();
      const delta = engine.stepsToScene(prefix);
      if (delta === 0) {
        setTourCaption(caption);
      } else if (Math.abs(delta) > 10) {
        setTourCaption(caption);
        engine.focusScene(prefix);
      } else {
        scrollSteps(delta, caption);
      }
    };
    const scrollBackHome = (delayMs: number) => {
      step(delayMs, () => {
        ensureSingle();
        const delta = engine.stepsToPhoto(startPhoto);
        if (delta === 0 || Math.abs(delta) > 10) {
          if (delta !== 0) restoreStart();
          const endHandle = setTimeout(() => {
            tourSeqTimers = [];
            tourCleanup = null;
            setTourPlaying(false);
            setTourCaption(null);
          }, 500);
          tourSeqTimers.push(endHandle);
          return;
        }
        setTourCaption('Scrolling back to where we began…');
        const count = Math.abs(delta);
        const dir: KeyCode = delta > 0 ? 'right' : 'left';
        const perStep = Math.round((count <= 2 ? 380 : count <= 4 ? 280 : 210) * TOUR_PACE);
        for (let i = 0; i < count; i++) {
          const handle = setTimeout(
            () => pressKey(dir, true, true),
            Math.round(320 * TOUR_PACE) + i * perStep,
          );
          tourSeqTimers.push(handle);
        }
        const endHandle = setTimeout(
          () => {
            tourSeqTimers = [];
            tourCleanup = null;
            setTourPlaying(false);
            setTourCaption(null);
          },
          Math.round(650 * TOUR_PACE) + count * perStep,
        );
        tourSeqTimers.push(endHandle);
      });
    };

    switch (id) {
      case 'burst':
        tourCleanup = restoreStart;
        scrollToScene('ot', 'Scrolling to the 5-frame river otter burst…');
        key(900, 'up', 'Press ▲ to open the bottom burst strip.');
        key(1500, 'right', 'Step through burst frames with ◀ ▶.');
        key(1100, 'right');
        key(1300, 'ael', 'Tap AE-L to pick a keeper (green dot).');
        key(1500, 'fn', 'Tap Fn to set the stack’s cover key frame.');
        key(1600, 'ael', 'Tap AE-L again to toggle the pick off.');
        key(1100, 'left');
        key(900, 'left');
        key(900, 'fn');
        key(1100, 'down', 'Press ▼ to close the strip.');
        key(1100, 'ok', 'Press OK on a collapsed stack for the full burst grid.');
        key(1500, 'right', 'Browse all frames at once with the selector.');
        key(1700, 'back', 'Press DISP/BACK to close the burst grid.');
        scrollBackHome(1000);
        break;
      case 'compare':
        tourCleanup = restoreStart;
        scrollToScene('pb', 'Scrolling to the 12-frame pebble splash burst…');
        key(950, 'afl', 'Press AF-L to compare two burst frames side-by-side.');
        key(1800, 'fr', 'Turn FRONT dial to swap the comparison frame.');
        key(1300, 'fr');
        key(1500, 'rr', 'Turn REAR right to zoom both frames together (2×)…');
        key(1300, 'rr', '…and 4× linked zoom.');
        key(1400, 'left', 'Pan both frames in sync with arrows or touch drag.');
        key(1000, 'right');
        key(1100, 'up');
        key(1400, 'afl', 'Press AF-L to unlink pan and adjust one side independently.');
        key(1500, 'afl', 'Press AF-L again to re-link.');
        key(1400, 'back', 'Press DISP/BACK to return to the photo.');
        scrollBackHome(950);
        break;
      case 'qgroup':
        tourCleanup = restoreStart;
        scrollToScene('iv', 'Scrolling to the 8-frame sunset interval stack…');
        key(950, 'q', 'Press Q on a stack for Group Quick Actions.');
        key(1700, 'down', 'Step down through Protect, RAW Conversion, and Load Recipe…');
        key(550, 'down');
        key(550, 'down');
        key(1400, 'ok', 'Open LOAD RECIPE TO SHOOT to save Velvia Sunset to any C1–C7 slot.');
        key(2100, 'back', 'Press DISP/BACK to cancel back to Q.');
        key(
          1100,
          'down',
          'Group actions also include Set Key Frame, Compare Picks, and Mark Others Reject.',
        );
        key(550, 'down');
        key(550, 'down');
        key(1700, 'back', 'Close Q, then open the strip to see Frame vs. Group scope.');
        key(1000, 'up');
        key(1100, 'q', 'Opening Q inside a stack shows THIS FRAME…');
        key(1700, 'fr', '…turn FRONT dial to switch live between THIS FRAME and THIS GROUP.');
        key(1900, 'back', 'Press DISP/BACK and ▼ to return cleanly.');
        key(900, 'down');
        scrollBackHome(950);
        break;
      case 'recipe':
        tourCleanup = restoreStart;
        scrollToScene('ol', 'Scrolling to the 5-frame skateboard burst…');
        key(950, 'back', 'Press DISP/BACK once for Clean view (no HUD).');
        key(1400, 'back', 'Press DISP/BACK again for Histogram, focus point & Recipe.');
        key(2000, 'ok', 'Press OK to switch to the CAMERA tab.');
        key(1800, 'ok', 'Press OK again for the FILE tab.');
        key(1800, 'up', '▲ still opens the burst strip right from Histogram view.');
        key(1700, 'down', '▼ closes the strip…');
        key(1100, 'back', '…and DISP/BACK returns to Standard view.');
        scrollBackHome(950);
        break;
      case 'library':
        tourCleanup = restoreStart;
        ensureSingle();
        setTourCaption('Zooming out from single view…');
        key(1100, 'rl', 'Turn REAR left to open the Library (4 per row, grouped by session).');
        key(2600, 'rl', 'Turn REAR left for a denser 6-per-row grid.');
        key(2400, 'rl', 'Turn REAR left again for the 9-per-row contact sheet.');
        key(2500, 'rr', 'Turn REAR right to zoom back in (6 per row)…');
        key(2100, 'rr', '…and back to 4 per row.');
        key(2100, 'fn', 'Press Fn to fan out all 56 frames in Flat view…');
        key(2900, 'fn', '…and Fn again to collapse bursts smoothly back into stacks.');
        key(2400, 'fr', 'Turn FRONT right for the Picks tab.');
        key(2500, 'fr', 'Turn FRONT right again for the visual Calendar view.');
        key(2800, 'fr', 'One more click opens the Playback Menu.');
        key(2500, 'back', 'Press DISP/BACK to return to the photo.');
        finish(900);
        break;
      case 'rejects': {
        const markedByDemo: { rejected: boolean }[] = [];
        const markCurrentRejected = (caption: string) => {
          setTourCaption(caption);
          const before = engine.st.photo;
          const wasRejected = before?.rejected ?? false;
          pressKey('erase', true, true);
          if (before && !wasRejected && before.rejected) {
            markedByDemo.push(before);
          }
        };
        const restoreDemoRejects = () => {
          for (const p of markedByDemo) p.rejected = false;
          markedByDemo.length = 0;
        };
        tourCleanup = () => {
          restoreDemoRejects();
          restoreStart();
        };

        scrollToScene('pb', 'Scrolling to the pebble burst to show safe culling across shots…');
        key(1000, 'up', 'Open the 12-frame pebble burst strip with ▲.');
        key(1300, 'left');
        step(1200, () =>
          markCurrentRejected('Tap ERASE to soft-reject a burst frame — nothing is deleted yet.'),
        );
        key(2100, 'down', 'Close the strip and move to a single portrait.');
        key(1100, 'left');
        step(1400, () =>
          markCurrentRejected('Tap ERASE to soft-reject this single portrait as well.'),
        );
        key(2100, 'left', 'Move to another burst (5-frame skateboard sequence)…');
        key(1300, 'up', 'Open its strip with ▲…');
        key(1200, 'left');
        step(1200, () => markCurrentRejected('…and soft-reject a frame from this burst too.'));
        key(2200, 'eraseLong', 'Hold ERASE for the Erase menu (safely defaults to CANCEL).');
        key(2100, 'up', 'Move up to ERASE REJECTS…');
        key(1600, 'ok', 'Press OK for the confirmation sheet.');
        key(1700, 'down', 'Choose REVIEW REJECTS…');
        key(
          1500,
          'ok',
          'Dedicated Reject Review grid — collects rejects from all bursts & photos.',
        );
        key(3000, 'erase', 'Tap ERASE right in the review grid to rescue (un-reject) a frame…');
        key(1500, 'back', 'Close Reject Review without deleting.');
        step(900, () => {
          restoreDemoRejects();
        });
        scrollBackHome(400);
        break;
      }
      case 'styles': {
        const prevTheme = engine.OPT.theme;
        const prevHud = engine.OPT.hudStyle;
        tourCleanup = () => {
          engine.setOption('theme', prevTheme);
          engine.setOption('hudStyle', prevHud);
          restoreStart();
        };
        scrollToScene('dg', 'Scrolling to the coastal dock-dive scene for HUD & theme styles…');
        step(1000, () => {
          setTourCaption('Photo HUD — Soft shadow (default).');
          engine.setOption('hudStyle', 'soft');
        });
        step(2100, () => {
          setTourCaption('Photo HUD — Crisp outline.');
          engine.setOption('hudStyle', 'outline');
        });
        step(2100, () => {
          setTourCaption('Photo HUD — Tight pills.');
          engine.setOption('hudStyle', 'pills');
        });
        step(2100, () => {
          setTourCaption('Photo HUD — Gradient scrim.');
          engine.setOption('hudStyle', 'scrim');
        });
        step(2100, () => {
          engine.setOption('hudStyle', prevHud);
          setTourCaption('Q menu — Fuji dark theme.');
          engine.setOption('theme', 'fuji');
          pressKey('q', true, true);
        });
        step(2300, () => {
          setTourCaption('Q menu — Focal theme.');
          engine.setOption('theme', 'default');
        });
        step(2300, () => {
          setTourCaption('Q menu — Glass theme (translucent frosted panels).');
          engine.setOption('theme', 'glass');
        });
        step(2500, () => {
          pressKey('back', true, true);
        });
        step(1000, () => {
          setTourCaption('Library grid — Fuji dark theme.');
          engine.setOption('theme', 'fuji');
          pressKey('rl', true, true);
        });
        step(2300, () => {
          setTourCaption('Library grid — Focal theme.');
          engine.setOption('theme', 'default');
        });
        step(2300, () => {
          setTourCaption('Library grid — Glass theme.');
          engine.setOption('theme', 'glass');
        });
        step(2500, () => {
          setTourCaption('Restoring your original theme and HUD.');
          engine.setOption('theme', prevTheme);
          engine.setOption('hudStyle', prevHud);
          pressKey('back', true, true);
        });
        scrollBackHome(800);
        break;
      }
    }
  };

  const triggerHintSlot = (id: HintSlotId) => {
    const label = snap().hints[id];
    if (!label) return;
    const key = hintSlotKey(id, snap());
    pressKey(key, true);
  };

  return (
    <>
      <header class="pb-header">
        <h1>Fujimod Playback Demo</h1>
        <button
          type="button"
          class={`pb-tour-toggle${allTourDone() ? ' done' : ''}${tourOpen() ? ' active' : ''}`}
          aria-expanded={tourOpen() ? 'true' : 'false'}
          onClick={(e) =>
            blurAnd(e, () => {
              stopTourPlayback();
              setTourOpen((v) => !v);
            })
          }
        >
          <span class="pb-tour-dot" aria-hidden="true">
            {allTourDone() ? '✓' : ''}
          </span>
          <span>
            {allTourDone()
              ? `Tour complete · ${TOUR_STEPS.length}/${TOUR_STEPS.length}`
              : `Guided tour · ${doneIds().length}/${TOUR_STEPS.length}`}
          </span>
        </button>
      </header>

      <Show when={tourOpen()}>
        <div class="pb-tour-bar" role="region" aria-label="Guided tour">
          <div class="pb-tour-main">
            <span class={`pb-tour-badge${currentStepDone() ? ' done' : ''}`}>
              {currentStepDone() ? '✓' : `${tourIdx() + 1}/${TOUR_STEPS.length}`}
            </span>
            <strong class="pb-tour-title">{currentStep().title}</strong>
            <span class="pb-tour-prompt">{tourCaption() ?? currentStep().prompt(snap())}</span>
          </div>
          <div class="pb-tour-actions">
            <button
              type="button"
              class={`pb-tour-try${tourPlaying() ? ' playing' : ''}`}
              onClick={(e) => blurAnd(e, () => runTourDemo(currentStep().id))}
            >
              {tourPlaying() ? 'Stop' : 'Show me'}
            </button>
            <button
              type="button"
              class="pb-tour-nav"
              aria-label="Previous tip"
              onClick={(e) => blurAnd(e, () => stepTour(-1))}
            >
              ‹
            </button>
            <button
              type="button"
              class={`pb-tour-nav${currentStepDone() && !tourPlaying() && !allTourDone() ? ' next-ready' : ''}`}
              aria-label="Next tip"
              onClick={(e) => blurAnd(e, () => stepTour(1))}
            >
              ›
            </button>
            <button
              type="button"
              class="pb-tour-nav"
              aria-label="Close guided tour"
              onClick={(e) =>
                blurAnd(e, () => {
                  stopTourPlayback();
                  setTourOpen(false);
                })
              }
            >
              ×
            </button>
          </div>
        </div>
      </Show>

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
                const isErase = id === 'erase';
                return (
                  <button
                    type="button"
                    class={`hs${label() ? '' : ' off'}`}
                    data-h={id}
                    disabled={!label()}
                    onPointerDown={
                      isErase
                        ? () => {
                            if (!label()) return;
                            hintEraseLongFired = false;
                            clearHintEraseHold();
                            hintEraseHoldTimer = setTimeout(() => {
                              hintEraseLongFired = true;
                              pressKey('eraseLong', true);
                            }, 550);
                          }
                        : undefined
                    }
                    onPointerUp={isErase ? clearHintEraseHold : undefined}
                    onPointerLeave={isErase ? clearHintEraseHold : undefined}
                    onPointerCancel={isErase ? clearHintEraseHold : undefined}
                    onClick={(e) =>
                      blurAnd(e, () => {
                        if (isErase && hintEraseLongFired) {
                          hintEraseLongFired = false;
                          return;
                        }
                        triggerHintSlot(id);
                      })
                    }
                  >
                    <kbd>{keyLabel}</kbd>
                    <span>{label()}</span>
                  </button>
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
                  class={ctlClass('', 'fl')}
                  data-k="fl"
                  aria-label="Front dial left"
                  onClick={() => pressKey('fl')}
                >
                  ‹
                </button>
                <button
                  type="button"
                  class={ctlClass('', 'fr')}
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
              <button
                type="button"
                class={ctlClass('key small', 'afl')}
                data-k="afl"
                onClick={() => pressKey('afl')}
              >
                AF-L
              </button>
              <div class="ctl-label">&nbsp;</div>
            </div>
            <div class="dial">
              <button
                type="button"
                class={ctlClass('key small', 'ael')}
                data-k="ael"
                onClick={() => pressKey('ael')}
              >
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
                  class={ctlClass('', 'rl')}
                  data-k="rl"
                  aria-label="Rear dial left"
                  onClick={() => pressKey('rl')}
                >
                  ‹
                </button>
                <button
                  type="button"
                  class={ctlClass('push', 'rp')}
                  data-k="rp"
                  aria-label="Rear dial push"
                  onClick={() => pressKey('rp')}
                >
                  PUSH
                </button>
                <button
                  type="button"
                  class={ctlClass('', 'rr')}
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
            <button
              type="button"
              class={ctlClass('key', 'q')}
              data-k="q"
              onClick={() => pressKey('q')}
            >
              Q
            </button>
            <button
              type="button"
              class={ctlClass('key', 'fn')}
              data-k="fn"
              onClick={() => pressKey('fn')}
            >
              Fn
            </button>
          </div>

          <div class="pad">
            <button
              type="button"
              class={ctlClass('u', 'up')}
              data-k="up"
              aria-label="Up"
              onClick={() => pressKey('up')}
            >
              ▲
            </button>
            <button
              type="button"
              class={ctlClass('l', 'left')}
              data-k="left"
              aria-label="Left"
              onClick={() => pressKey('left')}
            >
              ◀
            </button>
            <button
              type="button"
              class={ctlClass('ok', 'ok')}
              data-k="ok"
              onClick={() => pressKey('ok')}
            >
              MENU
              <br />
              OK
            </button>
            <button
              type="button"
              class={ctlClass('r', 'right')}
              data-k="right"
              aria-label="Right"
              onClick={() => pressKey('right')}
            >
              ▶
            </button>
            <button
              type="button"
              class={ctlClass('d', 'down')}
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
              class={ctlClass('key', 'play')}
              data-k="play"
              aria-label="Playback"
              onClick={() => pressKey('play')}
            >
              ▶︎
            </button>
            <button
              type="button"
              class={ctlClass('key red', 'erase')}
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
            <button
              type="button"
              class={ctlClass('key', 'back')}
              data-k="back"
              onClick={() => pressKey('back')}
            >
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
          <p class="pb-notes-lead">
            The guided tour walks through the same {TOUR_STEPS.length} steps.
          </p>
          <ol>
            <li>
              <strong>Grouped bursts:</strong> Press <kbd>▶</kbd> to step onto a burst, bracket, or
              interval stack, then press <kbd>▲</kbd> to step through frames in the bottom strip (
              <kbd>▼</kbd> closes it) or <kbd>OK</kbd> for the full group grid. <kbd>AE-L</kbd>{' '}
              picks keepers; inside a group, <kbd>Fn</kbd> sets the current frame as the cover key
              frame. Outside a group, <kbd>Fn</kbd> (or tapping <em>STACKED</em>) expands all 56
              frames flat or collapses sequences back into stacks.
            </li>
            <li>
              <strong>Side-by-side compare:</strong> Press <kbd>AF-L</kbd> to compare frames
              side-by-side. Turn the rear dial (<kbd>[</kbd> / <kbd>]</kbd>) to zoom both frames up
              to 8×, drag or use arrows to pan in sync, turn the front dial (<kbd>,</kbd> /{' '}
              <kbd>.</kbd>) to swap frames, or press <kbd>AF-L</kbd> again to unlink.
            </li>
            <li>
              <strong>Q quick actions:</strong> Press <kbd>Q</kbd> for actions. Inside a burst, turn
              the front dial (<kbd>,</kbd> / <kbd>.</kbd>) or tap <em>FRAME / GROUP</em> to switch
              scopes — batch-rate, reject all unpicked frames in one step, or save a photo&apos;s
              recipe straight into any <kbd>C1–C7</kbd> custom slot.
            </li>
            <li>
              <strong>Histogram &amp; recipe:</strong> Press <kbd>DISP/BACK</kbd> to cycle Standard
              → Clean → Histogram/Info. In Histogram view, press <kbd>OK</kbd> (or tap the tabs) to
              inspect full <em>RECIPE</em>, <em>CAMERA</em>, and <em>FILE</em> details while{' '}
              <kbd>▲</kbd> / <kbd>▼</kbd> still opens the group strip.
            </li>
            <li>
              <strong>Library &amp; Calendar:</strong> Turn the rear dial left (<kbd>[</kbd>) for
              the Library across 4 grid sizes (3 · 4 · 6 · 9 per row), or turn the front dial in
              single view to jump between sessions. In the Library, the front dial switches{' '}
              <em>All</em>, <em>Picks</em>, <em>Calendar</em>, and <em>Playback Menu</em>.
            </li>
            <li>
              <strong>Safe soft-rejects:</strong> Press <kbd>ERASE</kbd> to soft-reject a miss —
              nothing is deleted yet, and pressing again undoes. On a collapsed stack, the first
              press opens the stack so you never cull a hidden frame by mistake. Hold{' '}
              <kbd>ERASE</kbd> (or long-press a photo) for the erase menu, then choose{' '}
              <em>ERASE REJECTS</em> → <em>REVIEW REJECTS</em> to inspect every rejected frame and
              rescue any keepers before clearing them.
            </li>
            <li>
              <strong>Themes &amp; HUD:</strong> Switch between the <em>Fuji dark</em>,{' '}
              <em>Focal</em>, and <em>Glass</em> themes and try the <em>Photo HUD</em> styles under
              Display.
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
            stopTourPlayback();
            setDoneIds([]);
            setTourIdx(0);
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
