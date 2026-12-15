import { createSignal } from 'solid-js';
import { initialize } from 'fujimod';
import wasmUrl from '../../../../bindings/javascript/pkg/fujimod_bg.wasm?url';

declare const __USB_WASM_BYTES__: number;
const [downloadPercent, setDownloadPercent] = createSignal<number>();

export function trackDownload(
  response: Response,
  total: number,
  update: (percent: number) => void,
) {
  if (!response.ok || !response.body) return response;
  // Fetch decodes gzip/Brotli before delivering chunks. Content-Length can be compressed.
  let received = 0;
  let last = -1;
  const stream = response.body.pipeThrough(
    new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, controller) {
        received += chunk.byteLength;
        const percent = Math.min(99, Math.floor((received * 100) / total));
        if (percent !== last) update(percent);
        last = percent;
        controller.enqueue(chunk);
      },
      flush() {
        update(100);
      },
    }),
  );
  return new Response(stream, { headers: response.headers });
}

export function initializeUsb() {
  return initialize({
    // Only start a fetch if the shared SDK actually needs the module.
    get module_or_path() {
      setDownloadPercent(0);
      return fetch(wasmUrl).then((result) =>
        trackDownload(result, __USB_WASM_BYTES__, setDownloadPercent),
      );
    },
  });
}
export { downloadPercent };
