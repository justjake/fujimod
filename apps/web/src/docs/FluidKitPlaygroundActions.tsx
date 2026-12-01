import { createEffect, createMemo, createSignal, onSettled, Show } from 'solid-js';
import { tapStepTargets } from './fluid-kit-step-targets';

type PlaygroundSpeed = 1 | 0.25 | 0.1;

type ActionDriver = {
  labels: readonly string[];
  tapPoints: readonly (readonly [x: number, y: number])[];
};

const actionDrivers: Readonly<Record<string, ActionDriver>> = {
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
}) {
  const driver = createMemo(() => {
    const candidate = actionDrivers[props.caseId];
    if (
      !candidate ||
      props.steps.length === 0 ||
      props.steps.length !== candidate.labels.length ||
      props.steps.some((label, index) => label !== candidate.labels[index])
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
    tap(props.frame(), active.tapPoints[step()]);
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
