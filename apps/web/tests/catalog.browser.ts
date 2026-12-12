/** Qualify generated camera capabilities through the stock-boot development URL and panel UI. */
import { chromium, webkit } from 'playwright';
import assert from 'node:assert/strict';
import { readFile, mkdir, writeFile } from 'node:fs/promises';
import { resolve, sep } from 'node:path';
import type { Catalog } from '../src/catalog';

declare global {
  interface Window {
    catalogState?: { inputQueue?: { pending: number; active: unknown; completed: number } };
    catalogError?: string;
  }
}
const url = process.env.FUJIMOD_WEB_URL;
const manifest = process.env.FUJIMOD_TEST_CATALOG;
const files: Record<string, string> = JSON.parse(process.env.FUJIMOD_TEST_FIRMWARE_FILES || '{}');
// Vite can stream large firmware files over HTTP. A route.fulfill body
// travels as a single base64 DevTools message, which crashes Chromium on XP5.
const mounted: Record<string, string> = JSON.parse(process.env.FUJIMOD_LOCAL_FIRMWARES || '{}');
type MenuCheck = {
  sha256: string;
  rec: number;
  mode: number;
  modeSize?: 1 | 4;
  active: number;
  cursor: number;
  settleSeconds?: number;
};
const checks: Record<string, MenuCheck | null> | undefined = process.env.FUJIMOD_TEST_MENU
  ? JSON.parse(process.env.FUJIMOD_TEST_MENU)
  : undefined;
const output = process.env.FUJIMOD_TEST_OUTPUT;
const installed = process.env.FUJIMOD_TEST_INSTALLED_CATALOG === '1';
const runtime = process.env.FUJIMOD_TEST_RUNTIME;
if (runtime && installed) throw Error('Choose either a local runtime or installed assets.');
const browserName = process.env.FUJIMOD_TEST_BROWSER ?? 'chromium';
if (!['chromium', 'webkit'].includes(browserName)) throw Error('Unknown qualification browser.');
if (!url || !manifest || !output)
  throw Error('Set the web URL, generated catalog, DAT inputs and output directory.');
const catalog: Catalog = JSON.parse(await readFile(manifest, 'utf8'));
await mkdir(output, { recursive: true });
const browser = await (browserName === 'webkit' ? webkit : chromium).launch({ headless: true });
let failures = 0;
try {
  for (const firmware of catalog.firmwares.filter((entry) => entry.emulate)) {
    const stream = mounted[firmware.id];
    assert.ok(stream || files[firmware.id], `Missing DAT input for ${firmware.id}`);
    if (stream && files[firmware.id])
      assert.equal(resolve(stream), resolve(files[firmware.id]), 'Conflicting firmware sources');
    if (browserName === 'chromium' && firmware.bytes >= 75 * 1024 * 1024)
      assert.ok(stream, 'Set FUJIMOD_LOCAL_FIRMWARES on Vite and the test for large updates');
    const check = checks?.[firmware.id];
    if (checks) assert.notEqual(check, undefined, 'Missing qualification for ' + firmware.id);
    if (check) assert.equal(check.sha256, firmware.sha256);
    const context = await browser.newContext({ viewport: { width: 1440, height: 1000 } });
    await context.routeWebSocket('**/*', () => {});
    // This workflow captures errors directly; the preview's diagnostic collector is separate.
    await context.route('**/__browser-diagnostics.js', (route) =>
      route.fulfill({ contentType: 'text/javascript', body: '' }),
    );
    await context.route('**/__browser-diagnostics', (route) => route.fulfill({ status: 204 }));
    if (runtime || check) {
      await context.route(runtime ? '**/runtime/**' : '**/runtime/**/wasm.json', async (route) => {
        const pathname = new URL(route.request().url()).pathname;
        let file: string | undefined;
        if (runtime) {
          const directory = resolve(runtime);
          file = resolve(directory, decodeURIComponent(pathname.split('/runtime/')[1]!));
          assert.ok(file.startsWith(directory + sep), 'Runtime request escaped its directory');
          if (!check || !pathname.endsWith('/wasm.json')) return route.fulfill({ path: file });
        }
        // Sample confirmed firmware words through the worker's existing profiler.
        // These observations are confined to this test's browser context.
        assert.ok(check);
        const source: Record<string, unknown> = file
          ? JSON.parse(await readFile(file, 'utf8'))
          : await (await route.fetch()).json();
        source.observations = (['mode', 'active', 'cursor'] as const).map((name) => ({
          name,
          address: String(check[name]),
          size: name === 'mode' ? (check.modeSize ?? 4) : 4,
        }));
        await route.fulfill({ json: source });
      });
    }
    if (!installed)
      await context.route('**/runtime/catalog.json', (route) => route.fulfill({ json: catalog }));
    await context.route('**/local/firmware/**', (route) => {
      const requested = new URL(route.request().url());
      if (
        requested.origin !== new URL(url).origin ||
        requested.pathname !== `/local/firmware/${firmware.id}.dat`
      )
        return route.fulfill({ status: 404 });
      return stream ? route.continue() : route.fulfill({ path: files[firmware.id] });
    });
    await context.addInitScript(() => {
      const OriginalWorker = window.Worker;
      window.Worker = class extends OriginalWorker {
        constructor(...args: ConstructorParameters<typeof Worker>) {
          super(...args);
          this.addEventListener(
            'message',
            ({
              data,
            }: MessageEvent<{
              state?: Window['catalogState'];
              type?: string;
              error?: string;
              message?: string;
            }>) => {
              if (data.state) window.catalogState = data.state;
              if (data.type === 'error') window.catalogError = data.error;
              if (data.type === 'progress') console.log(`catalog progress: ${data.message}`);
            },
          );
        }
      };
    });
    const page = await context.newPage();
    if (installed) {
      const response: import('playwright').APIResponse = await page.request.get(
        new URL('runtime/catalog.json', url).href,
      );
      assert.equal(response.status(), 200);
      const served: Catalog = await response.json();
      assert.deepEqual(
        served.firmwares.find((entry) => entry.id === firmware.id),
        firmware,
      );
    }
    page.setDefaultTimeout(180000);
    const errors: string[] = [];
    page.on('pageerror', (error) => errors.push(error.message));
    page.on('console', (message) => {
      if (message.type() === 'error') console.error(message.text());
      if (message.text().startsWith('catalog progress:')) console.log(message.text());
    });
    try {
      console.log(`${firmware.id}: opening website with its stock firmware`);
      await page.goto(new URL(`/?scenario=camera-rec&firmware=${firmware.id}#workspace`, url).href);
      console.log(`${firmware.id}: waiting for cold boot`);
      await page.waitForFunction(
        () =>
          window.catalogError ||
          document.querySelector<HTMLElement>('#fault-heading')?.checkVisibility() ||
          document.querySelector(
            '#controls button[data-id="menu_ok_button"], #controls button[data-id="selector.press"]',
          ),
        undefined,
        { timeout: 1_800_000 },
      );
      assert.equal(await page.evaluate(() => window.catalogError), undefined);
      assert.equal(
        await page.locator('#fault-heading').isVisible(),
        false,
        await page.locator('#status').innerText(),
      );
      console.log(`${firmware.id}: cold boot completed`);
      async function settled() {
        await page.waitForFunction(() => {
          const queue = window.catalogState?.inputQueue;
          return window.catalogError || (queue && !queue.pending && !queue.active);
        });
        assert.equal(await page.evaluate(() => window.catalogError), undefined);
      }
      // Processor clocks range from 12 MHz to 1 GHz. Wait in camera seconds.
      async function waitForDisplay() {
        const start = await page.evaluate(() => window.cameraPerformance?.virtualSeconds ?? 0);
        await page.waitForFunction(
          (target) =>
            window.catalogError || (window.cameraPerformance?.virtualSeconds ?? 0) >= target,
          start + (check?.settleSeconds ?? 0.5),
        );
        assert.equal(await page.evaluate(() => window.catalogError), undefined);
      }
      async function press(id: string) {
        console.log(`${firmware.id}: pressing ${id}`);
        const before = await page.evaluate(() => window.catalogState?.inputQueue?.completed ?? 0);
        await page.locator(`#controls button[data-id="${id}"]`).click();
        await page.waitForFunction(
          (count) =>
            window.catalogError || (window.catalogState?.inputQueue?.completed ?? 0) >= count + 2,
          before,
        );
        await settled();
        // Readiness is observed from the running guest, with no UI fixture.
        await waitForDisplay();
      }
      await settled();
      console.log(`${firmware.id}: input queue settled`);
      await waitForDisplay();
      console.log(`${firmware.id}: initial guest interval completed`);
      const ids = await page
        .locator('#controls button[data-id]')
        .evaluateAll((buttons) => buttons.map((button) => button.getAttribute('data-id')));
      function contact(...choices: string[]) {
        const id = choices.find((candidate) => ids.includes(candidate));
        assert.ok(id, `Missing panel control among ${choices.join(', ')}`);
        return id;
      }
      const menuId = contact('menu_ok_button', 'selector.press');
      const downId = contact(
        'selector.down',
        'down_button',
        'selector_down_button',
        'focus_stick.down',
      );
      const backId = contact(
        'disp_back_button',
        'display_back_button',
        'disp_back_bluetooth_button',
      );
      const pixels = () =>
        page.locator('#lcd-source').evaluate(async (canvas: HTMLCanvasElement) => {
          const pixels = canvas.getContext('2d')!.getImageData(0, 0, canvas.width, canvas.height);
          const digest = await crypto.subtle.digest('SHA-256', pixels.data);
          return [...new Uint8Array(digest)]
            .map((byte) => byte.toString(16).padStart(2, '0'))
            .join('');
        });
      async function menuState() {
        const values = await page.evaluate(async () => {
          const profile = await window.cameraEngine!.profile(0);
          return profile.observations as Record<string, number[]>;
        });
        const word = (name: string) => {
          const bytes = Uint8Array.from(values[name]!);
          const width = name === 'mode' ? (check?.modeSize ?? 4) : 4;
          assert.equal(bytes.length, width);
          if (width === 1) return bytes[0]!;
          return new DataView(bytes.buffer).getUint32(0, true);
        };
        return { mode: word('mode'), active: word('active'), cursor: word('cursor') };
      }
      const shooting = await pixels();
      const rec = check && (await menuState());
      if (rec && check) {
        assert.equal(rec.mode, check.rec, 'Camera did not reach REC');
        assert.equal(rec.active, 0, 'A menu was already open before MENU');
      }
      await press(menuId);
      const menu = await pixels();
      const opened = check && (await menuState());
      if (opened) assert.equal(opened.active, 1, 'MENU did not open the camera menu');
      assert.notEqual(menu, shooting, 'MENU did not change the guest LCD');
      await page.screenshot({ path: `${output}/${firmware.id}-menu.png`, fullPage: true });
      await press(downId);
      const selection = await pixels();
      const moved = check && (await menuState());
      if (moved && opened) {
        assert.equal(moved.active, 1, 'DOWN closed the camera menu');
        assert.equal(moved.cursor, opened.cursor + 1, 'DOWN did not advance one row');
      }
      assert.notEqual(menu, selection, 'Selector did not change the guest LCD');
      await press(backId);
      const back = check && (await menuState());
      if (back && check) {
        assert.equal(back.active, 0, 'BACK left a menu open');
        assert.equal(back.mode, check.rec, 'BACK did not restore REC');
      }
      assert.deepEqual(errors, []);
      assert.equal(await page.evaluate(() => window.catalogError), undefined);
      await writeFile(
        `${output}/${firmware.id}-browser.json`,
        JSON.stringify({
          firmware: firmware.id,
          browser: browserName,
          sha256: firmware.sha256,
          pixels: { shooting, menu, selection },
          menuState: check ? { rec, opened, moved, back } : undefined,
          passed: true,
        }),
      );
      console.log(`${firmware.id}: browser boot, MENU, cursor and BACK passed`);
    } catch (error) {
      await page.screenshot({ path: `${output}/${firmware.id}-failure.png`, fullPage: true });
      console.error(await page.locator('body').innerText());
      await writeFile(
        `${output}/${firmware.id}-browser.json`,
        JSON.stringify({ firmware: firmware.id, passed: false, error: String(error) }),
      );
      failures++;
    }
    await context.close();
  }
  assert.equal(failures, 0, 'Every advertised camera must pass its website workflow');
} finally {
  await browser.close();
}
