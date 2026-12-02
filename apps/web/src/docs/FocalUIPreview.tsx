import { For, Show, createEffect, createSignal, onSettled } from 'solid-js';
import type { JSX } from '@solidjs/web';
import { KeyFace, PadFace } from '@fujimod/emulator-ui/ui/control-faces';
import type { FocalPreview } from './sdk-data';
import { highlightC } from './Markdown';
import { recoverPreviewContext } from './preview-context';

export type PreviewSourceTab = { label: string; code: string };

const directionKeys = new Map([
  ['up', { key: 'ArrowUp', label: 'Up' }],
  ['down', { key: 'ArrowDown', label: 'Down' }],
  ['left', { key: 'ArrowLeft', label: 'Left' }],
  ['right', { key: 'ArrowRight', label: 'Right' }],
  ['press', { key: 'Enter', label: 'MENU/OK' }],
]);

function PreviewControls(props: { sendKey: (key: string) => void }) {
  const render = (
    button: { key: string; label: string },
    className: string,
    content: JSX.Element,
  ) => (
    <button
      type="button"
      class={className}
      aria-label={button.label}
      onClick={() => props.sendKey(button.key)}
    >
      {content}
    </button>
  );
  return (
    <div class="sdk-preview-buttons" role="group" aria-label="Camera controls">
      <PadFace
        size="panel"
        part={{ kind: 'pad', marking: { face: ['MENU', 'OK'] } }}
        renderKey={(action, className, content) =>
          render(directionKeys.get(action)!, className, content)
        }
      />
      <KeyFace
        size="panel"
        part={{ kind: 'key', marking: { face: ['DISP', 'BACK'] } }}
        renderKey={(_action, className, content) =>
          render({ key: 'Escape', label: 'DISP/BACK' }, className, content)
        }
      />
    </div>
  );
}

export function FocalPreviewFrame(props: {
  preview: FocalPreview;
  title: string;
  onFrame?: (element: HTMLIFrameElement) => void;
}) {
  let frame!: HTMLIFrameElement;
  onSettled(() => recoverPreviewContext(frame));
  return (
    <div
      class="sdk-preview-screen"
      style={{ 'aspect-ratio': `${props.preview.width} / ${props.preview.height}` }}
    >
      <iframe
        ref={(element) => {
          frame = element;
          props.onFrame?.(element);
        }}
        src={props.preview.page}
        title={props.title}
        width={props.preview.width}
        height={props.preview.height}
        loading="lazy"
      />
    </div>
  );
}

/** A FocalUI preview running in Wasm, scaled to the surrounding column. */
export default function FocalUIPreview(props: {
  preview: FocalPreview;
  sourceTabs?: readonly PreviewSourceTab[];
  title?: string;
  speed?: 1 | 0.25 | 0.1;
  backdrop?: 'aurora' | 'stripes' | 'photo' | 'plain';
  theme?: 'light' | 'dark';
  onFrame?: (element: HTMLIFrameElement) => void;
}) {
  const title = () => props.title ?? props.preview.title;
  const [view, setView] = createSignal<'preview' | 'source' | PreviewSourceTab>('preview');
  const source = () => {
    const selected = view();
    return typeof selected === 'object' ? selected.code : highlightC(props.preview.source);
  };
  const [showControls, setShowControls] = createSignal(false);
  let frame: HTMLIFrameElement | undefined;
  createEffect(
    () => [props.speed, props.backdrop, props.theme] as const,
    ([speed, backdrop, theme]) => {
      const element = frame;
      if (!element || (speed === undefined && backdrop === undefined)) return;
      const origin = window.location.origin;
      const sendSettings = () => {
        const target = element.contentWindow;
        if (speed !== undefined) target?.postMessage({ type: 'focal-preview-speed', speed }, origin);
        if (backdrop !== undefined && theme !== undefined)
          target?.postMessage({ type: 'focal-preview-backdrop', backdrop, theme }, origin);
      };
      const onMessage = (event: MessageEvent<unknown>) => {
        if (event.source !== element.contentWindow || event.origin !== origin ||
            typeof event.data !== 'object' || event.data === null ||
            !('type' in event.data) || event.data.type !== 'focal-preview-ready') return;
        sendSettings();
      };
      element.addEventListener('load', sendSettings);
      window.addEventListener('message', onMessage);
      sendSettings();
      return () => {
        element.removeEventListener('load', sendSettings);
        window.removeEventListener('message', onMessage);
      };
    },
  );
  const sendKey = (key: string) => {
    frame?.contentWindow?.postMessage({ type: 'focal-preview-key', key }, window.location.origin);
  };
  return (
    <figure class="sdk-preview">
      <Show when={props.title} fallback={<h2 class="sdk-preview-title">{title()}</h2>}>
        <h3 class="sdk-preview-title">{title()}</h3>
      </Show>
      <div class="sdk-preview-toolbar">
        <div class="sdk-preview-tabs" role="tablist" aria-label={title()}>
          <button
            type="button"
            role="tab"
            aria-selected={view() === 'preview' ? 'true' : 'false'}
            onClick={() => {
              setView('preview');
            }}
          >
            Preview
          </button>
          <Show when={props.preview.source}>
            <button
              type="button"
              role="tab"
              aria-selected={view() === 'source' ? 'true' : 'false'}
              onClick={() => {
                setView('source');
              }}
            >
              {props.sourceTabs?.length ? 'Focal C' : 'Source'}
            </button>
          </Show>
          <For each={props.sourceTabs}>
            {(tab) => (
              <button type="button" role="tab"
                aria-selected={view() === tab ? 'true' : 'false'}
                onClick={() => setView(tab)}>
                {tab.label}
              </button>
            )}
          </For>
        </div>
        <Show when={view() === 'preview'}>
          <button
            type="button"
            aria-expanded={showControls() ? 'true' : 'false'}
            onClick={() => {
              setShowControls((visible) => !visible);
            }}
          >
            {showControls() ? 'Hide controls' : 'Show controls'}
          </button>
        </Show>
      </div>
      <div class="sdk-preview-stage" hidden={view() !== 'preview'}>
        <FocalPreviewFrame
          preview={props.preview}
          title={title()}
          onFrame={(element) => {
            frame = element;
            props.onFrame?.(element);
          }}
        />
        <Show when={showControls()}>
          <PreviewControls sendKey={sendKey} />
        </Show>
      </div>
      <Show when={view() !== 'preview'}>
        <pre class="sdk-code sdk-preview-source">
          <code>{source()}</code>
        </pre>
      </Show>
      <Show when={props.preview.description}>
        <figcaption>{props.preview.description}</figcaption>
      </Show>
    </figure>
  );
}
