import { createEffect, createMemo, createSignal, onSettled, Show } from 'solid-js';
import { tapStepTargets } from './fluid-kit-step-targets';

type PlaygroundSpeed = 1 | 0.25 | 0.1;

type ActionDriver =
  | {
      labels: readonly string[];
      tapPoints: readonly (readonly [x: number, y: number])[];
      actions?: never;
    }
  | {
      labels: readonly string[];
      tapPoints?: never;
      actions: readonly { targetId: string }[];
    };

const morphDriver: ActionDriver = {
  labels: ['Open', 'Close', 'Interrupt'],
  actions: [
    { targetId: 'morph:open' },
    { targetId: 'morph:close' },
    { targetId: 'morph:interrupt' },
  ],
};

export const fluidKitPlaygroundDrivers: Readonly<Record<string, ActionDriver>> = {
  ...tapStepTargets,
  // The native preview keeps the rail at 440×220. Its three stop hit targets are centered at
  // x=84, 220, and 356; the upstream step order is middle, right, left.
  'drag-snap': {
    labels: ['Middle', 'Right', 'Left'],
    tapPoints: [
      [220, 110],
      [356, 110],
      [84, 110],
    ],
  },
  'motion-glass': {
    labels: ['Add', 'Remove'],
    actions: [{ targetId: 'motion-glass:add' }, { targetId: 'motion-glass:remove' }],
  },
  'layout-accordion': {
    labels: ['Open Wi-Fi', 'Open Bluetooth', 'Close all'],
    actions: [
      { targetId: 'layout-accordion:open-wifi' },
      { targetId: 'layout-accordion:open-bluetooth' },
      { targetId: 'layout-accordion:close-all' },
    ],
  },
  'layout-list': {
    labels: ['Add', 'Remove', 'Shuffle'],
    actions: [
      { targetId: 'layout-list:add' },
      { targetId: 'layout-list:remove' },
      { targetId: 'layout-list:shuffle' },
    ],
  },
  'layout-grid': {
    labels: ['Warm', 'Cool', 'All'],
    actions: [
      { targetId: 'layout-grid:warm' },
      { targetId: 'layout-grid:cool' },
      { targetId: 'layout-grid:all' },
    ],
  },
  'layout-pill': {
    labels: ['Follow', 'Unfollow'],
    actions: [{ targetId: 'layout-pill:follow' }, { targetId: 'layout-pill:unfollow' }],
  },
  'layout-bench': {
    labels: ['Open', 'Close'],
    actions: [{ targetId: 'layout-bench:open' }, { targetId: 'layout-bench:close' }],
  },
  'motion-curve': {
    labels: ['Across', 'Back'],
    actions: [{ targetId: 'motion-curve:across' }, { targetId: 'motion-curve:back' }],
  },
  'motion-dialog': {
    labels: ['Open', 'Close'],
    actions: [{ targetId: 'motion-visibility:open' }, { targetId: 'motion-visibility:close' }],
  },
  'motion-popover': {
    labels: ['Open', 'Close', 'Open, close mid-way', 'Open'],
    actions: [
      { targetId: 'motion-visibility:open' },
      { targetId: 'motion-visibility:close' },
      { targetId: 'motion-visibility:interrupt' },
      { targetId: 'motion-visibility:open' },
    ],
  },
  'motion-hidden': {
    labels: ['Show', 'Hide', 'Show, hide mid-way'],
    actions: [
      { targetId: 'motion-visibility:open' },
      { targetId: 'motion-visibility:close' },
      { targetId: 'motion-visibility:interrupt' },
    ],
  },
  'indicator-menu': {
    labels: ['Love', 'Copy Link', 'Show in Store', 'Away'],
    actions: [
      { targetId: 'indicator-menu:love' },
      { targetId: 'indicator-menu:copy-link' },
      { targetId: 'indicator-menu:show-store' },
      { targetId: 'indicator-menu:away' },
    ],
  },
  'indicator-scaled': {
    labels: ['Albums', 'Artists', 'Songs', 'Away'],
    actions: [
      { targetId: 'indicator-scaled:albums' },
      { targetId: 'indicator-scaled:artists' },
      { targetId: 'indicator-scaled:songs' },
      { targetId: 'indicator-scaled:away' },
    ],
  },
  'indicator-sweep': {
    labels: ['Sweep'],
    actions: [{ targetId: 'indicator-sweep:sweep' }],
  },
  'blur-dock': {
    labels: ['Split', 'Dock'],
    actions: [{ targetId: 'blur-dock:split' }, { targetId: 'blur-dock:dock' }],
  },
  'blur-scroll': {
    labels: ['Scroll down', 'Scroll up'],
    actions: [{ targetId: 'blur-scroll:down' }, { targetId: 'blur-scroll:up' }],
  },
  'blur-edge': {
    labels: ['To the end', 'To the start'],
    actions: [{ targetId: 'blur-edge:end' }, { targetId: 'blur-edge:start' }],
  },
  'blur-lens': {
    labels: ['Lens', 'Glass'],
    actions: [{ targetId: 'blur-lens:lens' }, { targetId: 'blur-lens:glass' }],
  },
  'blur-clipped': {
    labels: ['Move', 'Back'],
    actions: [{ targetId: 'blur-clipped:move' }, { targetId: 'blur-clipped:back' }],
  },
  'drag-switch': {
    labels: ['On', 'Off'],
    actions: [{ targetId: 'drag-switch:on' }, { targetId: 'drag-switch:off' }],
  },
  'drag-sheet': {
    labels: ['Full', 'Half', 'Down'],
    actions: [
      { targetId: 'drag-sheet:full' },
      { targetId: 'drag-sheet:half' },
      { targetId: 'drag-sheet:down' },
    ],
  },
  'lift-below': {
    labels: ['Lift', 'Close'],
    actions: [{ targetId: 'lift:open' }, { targetId: 'lift:close' }],
  },
  'lift-above': {
    labels: ['Lift', 'Close'],
    actions: [{ targetId: 'lift:open' }, { targetId: 'lift:close' }],
  },
  'lift-edges': {
    labels: ['Left', 'Close', 'Right', 'Close'],
    actions: [
      { targetId: 'lift:left' },
      { targetId: 'lift:close' },
      { targetId: 'lift:right' },
      { targetId: 'lift:close' },
    ],
  },
  'lift-tall': {
    labels: ['Lift', 'Close'],
    actions: [{ targetId: 'lift:open' }, { targetId: 'lift:close' }],
  },
  'lift-message': {
    labels: ['Lift', 'Close'],
    actions: [{ targetId: 'lift:open' }, { targetId: 'lift:close' }],
  },
  'lift-preview': {
    labels: ['Lift', 'Close'],
    actions: [{ targetId: 'lift:open' }, { targetId: 'lift:close' }],
  },
  'lift-keys': {
    labels: ['Open'],
    actions: [{ targetId: 'lift:open' }],
  },
  'lift-page-scrolls': {
    labels: ['Lift, scroll, close'],
    actions: [{ targetId: 'lift:page-scrolls' }],
  },
  'lift-live': {
    labels: ['Lift', 'Close'],
    actions: [{ targetId: 'lift:open' }, { targetId: 'lift:close' }],
  },
  'lift-one-at-a-time': {
    labels: ['One, then the other'],
    actions: [{ targetId: 'lift:one-at-a-time' }],
  },
  'lift-scrolled': {
    labels: ['Scroll', 'Lift', 'Close'],
    actions: [
      { targetId: 'lift:scroll' },
      { targetId: 'lift:open' },
      { targetId: 'lift:close' },
    ],
  },
  'morph-corner': morphDriver,
  'morph-upward': morphDriver,
  'morph-capsule': morphDriver,
  'morph-field': morphDriver,
  'morph-group': morphDriver,
  'morph-over-group': morphDriver,
  'morph-squircle': morphDriver,
  'morph-far': morphDriver,
  'morph-edges': morphDriver,
};

function tap(frame: HTMLIFrameElement | undefined, [x, y]: readonly [number, number]): void {
  const target = frame?.contentWindow;
  if (!target) return;
  target.postMessage({ type: 'focal-preview-touch', phase: 1, x, y }, window.location.origin);
  target.postMessage({ type: 'focal-preview-touch', phase: 3, x, y }, window.location.origin);
}

export function FluidKitPlaygroundActions(props: {
  caseId: string;
  steps: readonly string[];
  speed: PlaygroundSpeed;
  frame: () => HTMLIFrameElement | undefined;
  allowedActionIds: readonly string[];
}) {
  const driver = createMemo(() => {
    const candidate = fluidKitPlaygroundDrivers[props.caseId];
    if (!candidate) return undefined;
    const hasPoints =
      candidate.tapPoints !== undefined && candidate.tapPoints.length === candidate.labels.length;
    const hasAllowedActions =
      candidate.actions !== undefined &&
      candidate.actions.length === candidate.labels.length &&
      candidate.actions.every(({ targetId }) => props.allowedActionIds.includes(targetId));
    if (
      props.steps.length === 0 ||
      props.steps.length !== candidate.labels.length ||
      props.steps.some((label, index) => label !== candidate.labels[index]) ||
      (!hasPoints && !hasAllowedActions)
    )
      return undefined;
    return candidate;
  });
  const [step, setStep] = createSignal(0);
  const [automatic, setAutomatic] = createSignal(false);
  const [ready, setReady] = createSignal(false);
  let timer = 0;

  const stopAuto = () => {
    window.clearTimeout(timer);
    timer = 0;
    setAutomatic(false);
  };
  createEffect(
    () => driver(),
    (active, previous) => {
      if (active !== previous) {
        stopAuto();
        setStep(0);
      }
    },
  );
  const next = () => {
    const active = driver();
    if (!active) return;
    if (active.actions) {
      props
        .frame()
        ?.contentWindow?.postMessage(
          { type: 'focal-preview-action', targetId: active.actions[step()].targetId },
          window.location.origin,
        );
    } else {
      tap(props.frame(), active.tapPoints[step()]);
    }
    setStep((current) => (current + 1) % active.labels.length);
  };
  const tick = () => {
    next();
    timer = window.setTimeout(tick, 1400 / props.speed);
  };

  onSettled(() => {
    const frame = props.frame();
    let observer: MutationObserver | undefined;
    const checkStatus = () => {
      const status = frame?.contentDocument?.querySelector<HTMLElement>('#status');
      if (!status) return;
      observer?.disconnect();
      if (status.dataset.state === 'ready') {
        setReady(true);
        observer = undefined;
        return;
      }
      observer = new MutationObserver(() => {
        if (status.dataset.state === 'ready') {
          setReady(true);
          observer?.disconnect();
        }
      });
      observer.observe(status, { attributes: true, attributeFilter: ['data-state'] });
    };
    const onLoad = () => {
      setReady(false);
      checkStatus();
    };
    frame?.addEventListener('load', onLoad);
    checkStatus();
    return () => {
      window.clearTimeout(timer);
      observer?.disconnect();
      frame?.removeEventListener('load', onLoad);
    };
  });

  return (
    <Show when={driver()} keyed>
      {(active) => (
        <div
          class="fluid-kit-speed fluid-kit-step-controls"
          role="group"
          aria-label="Playground steps"
        >
          <span aria-live="polite">
            {step() + 1} / {active.labels.length}
          </span>
          <button
            type="button"
            disabled={!ready()}
            aria-label={`Step: ${active.labels[step()]}`}
            onClick={() => {
              if (automatic()) stopAuto();
              next();
            }}
          >
            {active.labels[step()]}
          </button>
          <button
            type="button"
            disabled={!ready()}
            aria-pressed={automatic() ? 'true' : 'false'}
            onClick={() => {
              if (automatic()) {
                stopAuto();
                return;
              }
              setAutomatic(true);
              tick();
            }}
          >
            Auto
          </button>
        </div>
      )}
    </Show>
  );
}
