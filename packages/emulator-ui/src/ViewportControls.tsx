import { Show, createSignal, onSettled } from 'solid-js';
import { Icon } from './ui/icons';
import { SpeedGauge } from './ui/speed';
import type { EmulatorFeedbackActions } from './Feedback';
import './viewport-controls.css';

/** The short bar under the display: camera, firmware picker, speed, webcam and feedback. */
export function ViewportControls(props: {
  active: boolean;
  title: string;
  speed?: number;
  webcamSupported?: boolean;
  webcamActive?: boolean;
  webcamBusy?: boolean;
  webcamDisabled?: boolean;
  webcamError?: string;
  toggleWebcam?: () => void;
  /** Whether the camera is held to the wall clock; absent where it always is. */
  realTime?: boolean;
  toggleRealTime?: () => void;
  /** Whether the display is shown at the camera's physical size; absent where it cannot be. */
  actualSize?: boolean;
  toggleActualSize?: () => void;
  /** Start the camera again from its files, where the host can. */
  restart?: () => void;
  /** Show the session log, where the host keeps one. */
  showLog?: () => void;
  modSupported: boolean;
  modEnabled: boolean;
  modDisabled: boolean;
  feedback?: EmulatorFeedbackActions;
  selectMod: (enabled: boolean) => void;
}) {
  const [picking, setPicking] = createSignal(false);
  const [fullscreen, setFullscreen] = createSignal(false);
  let bar: HTMLDivElement | undefined;
  let picker: HTMLDivElement | undefined;
  let trigger: HTMLButtonElement | undefined;
  function close() {
    setPicking(false);
    trigger?.focus();
  }
  onSettled(() => {
    const outside = (event: PointerEvent) => {
      if (picker && event.target instanceof Node && !picker.contains(event.target))
        setPicking(false);
    };
    const changed = () =>
      setFullscreen(
        !!document.fullscreenElement || !!stage()?.classList.contains('stage-fullscreen'),
      );
    const escape = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && stage()?.classList.contains('stage-fullscreen'))
        toggleFullscreen();
    };
    document.addEventListener('pointerdown', outside);
    document.addEventListener('fullscreenchange', changed);
    document.addEventListener('keydown', escape);
    return () => {
      document.removeEventListener('pointerdown', outside);
      document.removeEventListener('fullscreenchange', changed);
      document.removeEventListener('keydown', escape);
    };
  });
  const stage = () => bar?.closest<HTMLElement>('.stage') ?? undefined;
  /** Full screen holds the display and its controls. The Fullscreen API is used where the browser
   * offers it for elements; iPhone Safari gets a page-filling stage. */
  function toggleFullscreen() {
    const element = stage();
    if (!element) return;
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (element.classList.contains('stage-fullscreen')) {
      element.classList.remove('stage-fullscreen');
      setFullscreen(false);
    } else if (document.fullscreenEnabled && element.requestFullscreen)
      void element.requestFullscreen();
    else {
      element.classList.add('stage-fullscreen');
      setFullscreen(true);
    }
  }
  const choose = (enabled: boolean) => {
    close();
    if (enabled !== props.modEnabled) props.selectMod(enabled);
  };
  return (
    <div
      ref={(element) => (bar = element)}
      id="viewer-tools"
      class="viewport-bar"
      data-ready={String(props.feedback?.ready ?? true)}
      role="toolbar"
      aria-label="Camera"
      // An idle viewer shows the bar only to recover a saved report.
      hidden={!props.active && !props.feedback?.saved}
    >
      <Show when={props.active}>
        <span id="camera-title">{props.title}</span>
        <Show when={props.modSupported}>
          <div
            ref={(element) => (picker = element)}
            id="firmware-mode"
            class="firmware-picker"
            onKeyDown={(event) => {
              if (event.key === 'Escape' && picking()) {
                event.preventDefault();
                event.stopPropagation();
                close();
              }
            }}
          >
            <button
              ref={(element) => (trigger = element)}
              type="button"
              aria-haspopup="menu"
              aria-expanded={picking() ? 'true' : 'false'}
              aria-label="Firmware"
              disabled={props.modDisabled}
              onClick={() => setPicking(!picking())}
            >
              {props.modEnabled ? 'FujiMod' : 'Unmodded'}
              <Icon name="chevron" size={12} />
            </button>
            <Show when={picking()}>
              <div class="firmware-menu" role="menu" aria-label="Firmware">
                {[
                  { value: true, label: 'FujiMod' },
                  { value: false, label: 'Unmodded' },
                ].map((option) => (
                  <button
                    type="button"
                    role="menuitemradio"
                    aria-checked={props.modEnabled === option.value ? 'true' : 'false'}
                    data-mod-enabled={String(option.value)}
                    onClick={() => choose(option.value)}
                  >
                    <span class="firmware-check">
                      {props.modEnabled === option.value ? '✓' : ''}
                    </span>
                    {option.label}
                  </button>
                ))}
              </div>
            </Show>
          </div>
        </Show>
        <Show when={props.speed !== undefined && Number.isFinite(props.speed)}>
          <SpeedGauge speed={props.speed!} />
        </Show>
        <Show when={props.toggleRealTime}>
          <button id="real-time-toggle" type="button" onClick={() => props.toggleRealTime?.()}>
            {props.realTime ? 'Limit 100%' : 'No limit'}
          </button>
        </Show>
        <Show when={props.toggleActualSize}>
          <button
            id="actual-size-toggle"
            type="button"
            title={
              props.actualSize
                ? 'The display is the size of the camera’s screen. Click to fill the window.'
                : 'The display fills the window. Click to show it at the camera’s size.'
            }
            onClick={() => props.toggleActualSize?.()}
          >
            {props.actualSize ? 'Actual size' : 'Fit'}
          </button>
        </Show>
        <Show when={props.restart}>
          <button
            id="restart-camera"
            type="button"
            title="Start the camera again from its firmware and snapshot"
            onClick={() => props.restart?.()}
          >
            <Icon name="power" size={14} />
            Restart
          </button>
        </Show>
        <Show when={props.showLog}>
          <button
            id="show-log"
            type="button"
            title="Show the session log"
            onClick={() => props.showLog?.()}
          >
            <Icon name="file" size={14} />
            Log
          </button>
        </Show>
      </Show>
      <span class="viewport-bar-spacer" />
      <Show when={props.active && props.webcamSupported}>
        <Show when={props.webcamError}>
          <span class="webcam-error" role="status">
            {props.webcamError}
          </span>
        </Show>
        <button
          id="webcam-toggle"
          type="button"
          aria-label={
            props.webcamActive || props.webcamBusy ? 'Disable webcam input' : 'Enable webcam input'
          }
          title={
            props.webcamActive || props.webcamBusy ? 'Disable webcam input' : 'Enable webcam input'
          }
          aria-pressed={props.webcamActive ? 'true' : 'false'}
          aria-busy={props.webcamBusy ? 'true' : 'false'}
          disabled={props.webcamDisabled}
          onClick={() => props.toggleWebcam?.()}
        >
          <Icon name="camera" size={16} />
        </button>
      </Show>
      <Show when={props.active && props.feedback}>
        <button
          type="button"
          id="feedback-open"
          aria-label="Report a bug or idea"
          title="Report a bug or idea"
          disabled={!props.feedback?.ready}
          onClick={() => props.feedback?.open()}
        >
          <Icon name="bug" size={16} />
        </button>
      </Show>
      <Show when={props.feedback?.saved}>
        <button
          type="button"
          id="feedback-recover"
          aria-label="Download saved report"
          title="Download saved report"
          onClick={() => props.feedback?.recover()}
        >
          <Icon name="download" size={16} />
        </button>
      </Show>
      <Show when={props.active}>
        <button
          type="button"
          id="fullscreen-toggle"
          aria-label={fullscreen() ? 'Exit full screen' : 'Full screen'}
          title={fullscreen() ? 'Exit full screen' : 'Full screen'}
          aria-pressed={fullscreen() ? 'true' : 'false'}
          onClick={toggleFullscreen}
        >
          <Icon name={fullscreen() ? 'minimize' : 'maximize'} size={16} />
        </button>
      </Show>
    </div>
  );
}
