import { Show } from 'solid-js';
import type { Firmware } from '../catalog';
import type { CameraSupport } from '../home/state';
import './launcher.css';

export function CameraLauncher(props: {
  ready: boolean;
  target?: CameraSupport;
  busy: boolean;
  message: string;
  error: boolean;
  launch: (firmware: Firmware, enabled: boolean) => void;
}) {
  return (
    <div class={{ launcher: true, 'launcher-pending': !props.ready }}>
      <button
        class="launch-fujimod"
        disabled={!props.target || props.busy}
        onClick={() => {
          if (props.target) props.launch(props.target.firmware, props.target.mod);
        }}
      >
        {props.target && !props.target.mod
          ? 'Launch ' + props.target.firmware.model
          : 'Launch Fujimod'}
      </button>
      <Show when={props.error && props.message}>
        <p class="launch-error" role="alert">
          {props.message}
        </p>
      </Show>
    </div>
  );
}
