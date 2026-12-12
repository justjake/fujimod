import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';
import type { D1Database } from '@cloudflare/workers-types';
import { serveRequest } from '../worker.ts';

const pages = vi.fn(
  async (request: Request) =>
    new Response(`page ${new URL(request.url).pathname}`, {
      headers: { 'Content-Type': 'text/html' },
    }),
);
function serve(path: string, navigate: boolean, makeAuth?: Parameters<typeof serveRequest>[3]) {
  return serveRequest(
    new Request(`https://fujimod.com${path}`, {
      headers: navigate ? { 'Sec-Fetch-Mode': 'navigate' } : {},
    }),
    {
      ASSETS: { fetch: pages },
      RELEASES: { get: async () => null, put: async () => {} },
      AUTH_DB: {} as D1Database,
      BETTER_AUTH_SECRET: 'test-secret-test-secret-test-secret',
      GOOGLE_CLIENT_ID: 'test-client-id',
      GOOGLE_CLIENT_SECRET: 'test-client-secret',
    },
    { waitUntil() {} },
    makeAuth,
  );
}
beforeEach(() => {
  vi.stubGlobal('caches', {
    open: async () => ({ match: async () => undefined, put: async () => {} }),
  });
});
afterEach(() => {
  pages.mockClear();
  vi.unstubAllGlobals();
});

test('latest and numbered release pages pass through to the website with the selected camera', async () => {
  for (const path of [
    '/releases/latest',
    '/releases/latest/',
    '/releases/0.2.5/',
    '/releases/0.2.5',
  ]) {
    const response = await serve(path + '?body=x70&body=xe2s', true);
    expect(await response.text()).toBe('page ' + path);
    expect(new URL(pages.mock.calls.at(-1)![0].url).search).toBe('?body=x70&body=xe2s');
  }
});

test('a browser opening a missing release address gets the Page not found page', async () => {
  const response = await serve('/releases/no/such/path', true);
  expect(response.status).toBe(404);
  expect(response.headers.get('Cache-Control')).toBe('no-store');
  expect(await response.text()).toBe('page /404');
});

test('other clients keep the plain failure', async () => {
  const response = await serve('/releases/no/such/path', false);
  expect(response.status).toBe(404);
  expect(await response.text()).toBe('Release route not found.');
  expect(pages).not.toHaveBeenCalled();
});

test('a Worker crash shows the Something went wrong page', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  const crash = () => {
    throw Error('auth exploded');
  };
  const response = await serve('/api/auth/callback/google', true, crash);
  expect(response.status).toBe(500);
  expect(await response.text()).toBe('page /500');
  const plain = await serve('/api/auth/callback/google', false, crash);
  expect(plain.status).toBe(500);
  expect(await plain.text()).toBe('Internal error.');
});

test('a GitHub outage shows the Temporarily unavailable page', async () => {
  vi.stubGlobal('fetch', async () => new Response(null, { status: 503 }));
  const response = await serve('/releases/v0.2.0/patches.json', true);
  expect(response.status).toBe(502);
  expect(await response.text()).toBe('page /503');
});

test('a version published after prerender uses the shared release page without a redirect', async () => {
  pages.mockResolvedValueOnce(new Response('missing', { status: 404 }));
  const response = await serve('/releases/0.9.0/?body=x70', true);
  expect(response.status).toBe(200);
  expect(await response.text()).toBe('page /releases/latest/');
  expect(new URL(pages.mock.calls.at(-1)![0].url).search).toBe('?body=x70');
});
