import { expect, test } from 'vite-plus/test';
import { trackDownload } from './usb-startup';

test('counts decoded bytes while streaming WASM and preserves the MIME type', async () => {
  const body = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(new Uint8Array([0, 97]));
      controller.enqueue(new Uint8Array([115, 109]));
      controller.close();
    },
  });
  const progress: number[] = [];
  const response = trackDownload(
    new Response(body, {
      headers: {
        'Content-Type': 'application/wasm',
        'Content-Length': '2',
        'Content-Encoding': 'gzip',
      },
    }),
    4,
    (value) => progress.push(value),
  );
  expect(response.headers.get('Content-Type')).toBe('application/wasm');
  expect([...new Uint8Array(await response.arrayBuffer())]).toEqual([0, 97, 115, 109]);
  expect(progress).toEqual([50, 99, 100]);
});
