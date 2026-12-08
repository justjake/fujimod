import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  errorKey,
  errorRecord,
  groupErrors,
  readComplete,
  type ErrorRecord,
} from './error-logs.ts';

await test('one failure groups together across builds and browsers’ minified names', () => {
  assert.equal(
    errorKey("TypeError: undefined is not a function (near '...e of r.body...')"),
    errorKey("TypeError: undefined is not a function (near '...t of a.body...')"),
  );
  assert.equal(
    errorKey('TypeError: a.body is not async iterable'),
    'TypeError: _.body is not async iterable',
  );
  assert.equal(
    errorKey(
      'Failed to fetch dynamically imported module: https://fujimod.com/assets/x70-BS_bxsJs.js',
    ),
    errorKey(
      'Failed to fetch dynamically imported module: https://fujimod.com/assets/x70-CuBZ1KWI.js',
    ),
  );
  assert.notEqual(errorKey('Error: Emulator closed.'), errorKey('Error: Load failed'));
});

await test('groups count records and page loads, most frequent first', () => {
  const record = (message: string, session: string, time: number): ErrorRecord => ({
    time,
    origin: 'browser',
    service: 'sharing',
    kind: 'console',
    message,
    page: '/',
    browser: 'Safari 26.6',
    session,
  });
  const groups = groupErrors([
    record('TypeError: a.body is not async iterable', 'one', 1),
    record('TypeError: r.body is not async iterable', 'two', 3),
    record('TypeError: r.body is not async iterable', 'two', 2),
    record('Error: Emulator closed.', 'one', 4),
  ]);
  assert.deepEqual(
    groups.map((group) => [group.count, group.sessions, group.first, group.last]),
    [
      [3, 2, 1, 3],
      [1, 1, 4, 4],
    ],
  );
  assert.deepEqual(groups[0].browsers, [['Safari 26.6', 3]]);
});

await test('a sampled window is read again in halves until every event is read', async () => {
  const events = Array.from({ length: 40 }, (_, index) => index * 100_000);
  const reads: number[] = [];
  const read = async ({ from, to }: { from: number; to: number }) => {
    const inside = events.filter((time) => time >= from && time < to);
    reads.push(to - from);
    // Like Workers Logs, a long window answers with a sample.
    return {
      events: to - from > 1_000_000 ? inside.filter((_, i) => i % 10 === 0) : inside,
      total: inside.length,
    };
  };
  const result = await readComplete({ from: 0, to: 4_000_000 }, read);
  assert.deepEqual(
    [...result].sort((a, b) => a - b),
    events,
  );
  assert.ok(reads.length > 1);
});

await test('browser reports and Worker exceptions become records', () => {
  const browser = errorRecord({
    timestamp: 5,
    $metadata: { id: 'a', service: 'fujimod-usb-sharing', error: 'TypeError: Load failed' },
    source: {
      source: 'website-client',
      error: { kind: 'console', message: 'TypeError: Load failed' },
      client: {
        session: 's',
        page: 'https://fujimod.com/dev-tools/',
        build: 'b',
        device: { browser: 'Safari 27.2' },
      },
    },
  });
  assert.deepEqual(
    [browser.origin, browser.kind, browser.page, browser.browser, browser.session],
    ['browser', 'console', '/dev-tools/', 'Safari 27.2', 's'],
  );
  const worker = errorRecord({
    timestamp: 6,
    $metadata: { id: 'b', service: 'fujimod-web', error: 'Error: boom' },
    $workers: { scriptName: 'fujimod-web', event: { request: { path: '/releases/list' } } },
  });
  assert.deepEqual(
    [worker.origin, worker.kind, worker.message, worker.page],
    ['worker', 'exception', 'Error: boom', '/releases/list'],
  );
});
