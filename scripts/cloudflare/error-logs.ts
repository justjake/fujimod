/** Every recorded FujiMod error in one report: website visitors' browser errors and
 * Worker errors from Workers Logs, Worker exceptions from Workers analytics, and
 * HTTP 5xx answers to visitors. Errors are grouped by their message with minified
 * names, asset hashes, IDs and numbers removed, most frequent first, so a failure
 * shows up whatever a browser calls it.
 *
 *   node scripts/cloudflare/error-logs.ts [--hours 168] [--grep REGEX] [--json]
 */
import { parseArgs } from 'node:util';
import { accountId, cloudflareToken } from './auth.ts';

const api = 'https://api.cloudflare.com/client/v4';
const zoneName = 'fujimod.com';
const workers = ['fujimod-web', 'fujimod-usb-sharing'];
/** Workers Logs keeps seven days. */
const maxHours = 168;
/** Workers Logs answers a short window with every event; longer ones are sampled. */
const windowMs = 6 * 3600_000;
const smallestWindowMs = 60_000;
const pageSize = 2000;

export interface ErrorRecord {
  time: number;
  /** `browser`: a visitor's page reported it; `worker`: a Worker logged or threw it. */
  origin: 'browser' | 'worker';
  service: string;
  kind: string;
  message: string;
  stack?: string;
  page?: string;
  browser?: string;
  build?: string;
  session?: string;
}

export interface ErrorGroup {
  key: string;
  count: number;
  sessions: number;
  first: number;
  last: number;
  sample: ErrorRecord;
  kinds: [string, number][];
  pages: [string, number][];
  browsers: [string, number][];
  builds: number;
}

function shortNames(text: string) {
  return text.replace(/(?<![\w$])[A-Za-z_$][\w$]?(?![\w$])/g, '_');
}

/** The grouping key: the message without what changes between builds and visits. */
export function errorKey(message: string): string {
  return message
    .replace(/\(near '([^']*)'\)/g, (_, near: string) => `(near '${shortNames(near)}')`)
    .replace(/(\/assets\/[\w.]+?)-[\w-]{8}\.(js|mjs|css|wasm)\b/g, '$1-*.$2')
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, '<id>')
    .replace(/\b0x[0-9a-f]+\b/gi, '0x…')
    .replace(/(?<![\w$.])[A-Za-z_$][\w$]?(?=\.[A-Za-z_$])/g, '_')
    .replace(/\b\d{3,}\b/g, 'N')
    .slice(0, 400);
}

function counted(values: (string | undefined)[]): [string, number][] {
  const counts = new Map<string, number>();
  for (const value of values) if (value) counts.set(value, (counts.get(value) ?? 0) + 1);
  return [...counts].sort((a, b) => b[1] - a[1]);
}

export function groupErrors(records: readonly ErrorRecord[]): ErrorGroup[] {
  const byKey = new Map<string, ErrorRecord[]>();
  for (const record of records) {
    const key = `${record.origin}\n${errorKey(record.message)}`;
    byKey.set(key, [...(byKey.get(key) ?? []), record]);
  }
  return [...byKey]
    .map(([key, list]) => {
      const times = list.map((record) => record.time);
      return {
        key: key.split('\n')[1],
        count: list.length,
        sessions: new Set(list.map((record) => record.session ?? record.time)).size,
        first: Math.min(...times),
        last: Math.max(...times),
        sample: list.reduce((a, b) => (b.time > a.time ? b : a)),
        kinds: counted(list.map((record) => record.kind)),
        pages: counted(list.map((record) => record.page)),
        browsers: counted(list.map((record) => record.browser)),
        builds: new Set(list.map((record) => record.build).filter(Boolean)).size,
      };
    })
    .sort((a, b) => b.count - a.count || b.last - a.last);
}

interface Window {
  from: number;
  to: number;
}
export interface WindowResult<T> {
  events: T[];
  /** Matching events Workers Logs holds for the window. */
  total: number;
}

/** Read every event: a window whose answer holds fewer events than its total was
 * sampled or cut off, so it is read again as two halves. */
export async function readComplete<T>(
  window: Window,
  read: (window: Window) => Promise<WindowResult<T>>,
  incomplete: (window: Window, got: number, total: number) => void = () => {},
): Promise<T[]> {
  const result = await read(window);
  if (result.events.length >= result.total) return result.events;
  if (window.to - window.from <= smallestWindowMs) {
    incomplete(window, result.events.length, result.total);
    return result.events;
  }
  const middle = Math.floor((window.from + window.to) / 2);
  const halves = await Promise.all([
    readComplete({ from: window.from, to: middle }, read, incomplete),
    readComplete({ from: middle, to: window.to }, read, incomplete),
  ]);
  return halves.flat();
}

interface TelemetryEvent {
  timestamp: number;
  source?: unknown;
  $metadata: { id: string; service?: string; error?: string; message?: string; level?: string };
  $workers?: { scriptName?: string; event?: { request?: { path?: string } } };
}
interface WebsiteClientSource {
  source: 'website-client';
  error?: { kind?: string; message?: string; stack?: string };
  client?: { session?: string; page?: string; build?: string; device?: { browser?: string } };
}

export function errorRecord(event: TelemetryEvent): ErrorRecord {
  const meta = event.$metadata;
  const source = event.source as Partial<WebsiteClientSource> | undefined;
  if (source && typeof source === 'object' && source.source === 'website-client') {
    const { error = {}, client = {} } = source;
    let page = client.page;
    try {
      if (page) page = new URL(page).pathname;
    } catch {
      /* Keep the page as sent. */
    }
    return {
      time: event.timestamp,
      origin: 'browser',
      service: meta.service ?? '',
      kind: error.kind ?? 'error',
      message: error.message ?? meta.error ?? '',
      stack: error.stack,
      page,
      browser: client.device?.browser,
      build: client.build,
      session: client.session,
    };
  }
  return {
    time: event.timestamp,
    origin: 'worker',
    service: meta.service ?? event.$workers?.scriptName ?? '',
    kind: meta.error ? 'exception' : (meta.level ?? 'error'),
    message: meta.error ?? meta.message ?? '',
    page: event.$workers?.event?.request?.path,
  };
}

async function cloudflare<T>(token: string, path: string, body: unknown): Promise<T> {
  for (let attempt = 1; ; attempt++) {
    const response = await fetch(`${api}${path}`, {
      method: 'POST',
      headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (response.status === 429 && attempt < 5) {
      await new Promise((resolve) => setTimeout(resolve, attempt * 2000));
      continue;
    }
    const json = (await response.json()) as {
      success?: boolean;
      errors?: unknown[];
      result?: unknown;
      data?: unknown;
    };
    if (!response.ok || json.success === false || (json.errors && json.errors.length))
      throw Error(`Cloudflare ${path} failed (${response.status}): ${JSON.stringify(json.errors)}`);
    return (json.result ?? json.data) as T;
  }
}

/** Uncaught Worker exceptions, and console.error/console.log lines at error level. */
const errorFilters = {
  filterCombination: 'or',
  filters: [
    { key: '$metadata.error', operation: 'exists', type: 'string' },
    { key: '$metadata.level', operation: 'eq', type: 'string', value: 'error' },
  ],
};

async function readWindow(token: string, window: Window): Promise<WindowResult<TelemetryEvent>> {
  const path = `/accounts/${accountId}/workers/observability/telemetry/query`;
  const timeframe = { from: window.from, to: window.to };
  const [events, totals] = await Promise.all([
    cloudflare<{ events?: { events?: TelemetryEvent[] } }>(token, path, {
      queryId: 'fujimod-error-logs',
      timeframe,
      view: 'events',
      limit: pageSize,
      parameters: errorFilters,
    }),
    cloudflare<{ calculations?: { aggregates?: { count?: number }[] }[] }>(token, path, {
      queryId: 'fujimod-error-logs',
      timeframe,
      view: 'calculations',
      parameters: { ...errorFilters, calculations: [{ operator: 'count' }] },
    }),
  ]);
  const list = events.events?.events ?? [];
  const total = totals.calculations?.[0]?.aggregates?.[0]?.count ?? list.length;
  return { events: list, total };
}

async function mapLimited<T, R>(items: readonly T[], limit: number, map: (item: T) => Promise<R>) {
  const results: R[] = new Array(items.length);
  let next = 0;
  await Promise.all(
    Array.from({ length: Math.min(limit, items.length) }, async () => {
      while (next < items.length) {
        const index = next++;
        results[index] = await map(items[index]);
      }
    }),
  );
  return results;
}

export async function readErrorLogs(
  token: string,
  from: number,
  to: number,
  incomplete?: (window: Window, got: number, total: number) => void,
): Promise<ErrorRecord[]> {
  const windows: Window[] = [];
  for (let start = from; start < to; start += windowMs)
    windows.push({ from: start, to: Math.min(start + windowMs, to) });
  const lists = await mapLimited(windows, 4, (window) =>
    readComplete(window, (part) => readWindow(token, part), incomplete),
  );
  const seen = new Set<string>();
  return lists
    .flat()
    .filter((event) => !seen.has(event.$metadata.id) && seen.add(event.$metadata.id))
    .map(errorRecord);
}

interface Analytics {
  exceptions: { script: string; status: string; requests: number; errors: number }[];
  http5xx: { status: number; path: string; count: number }[];
}

async function graphql<T>(token: string, query: string): Promise<T> {
  return cloudflare<T>(token, '/graphql', { query });
}

/** Worker failures and visitor-facing 5xx answers from analytics, which keeps no
 * messages but counts every request, including the Workers that log none. Requests
 * without a user agent are the Workers' own cache lookups, whose misses read 504. */
async function readAnalytics(token: string, from: number, to: number): Promise<Analytics> {
  const zones = await fetch(`${api}/zones?name=${zoneName}`, {
    headers: { Authorization: `Bearer ${token}` },
  }).then((response) => response.json() as Promise<{ result: { id: string }[] }>);
  const zone = zones.result[0]?.id;
  const since = new Date(from).toISOString(),
    until = new Date(to).toISOString();
  const data = await graphql<{
    viewer: {
      accounts: {
        workersInvocationsAdaptive: {
          sum: { requests: number; errors: number };
          dimensions: { scriptName: string; status: string };
        }[];
      }[];
      zones: {
        httpRequestsAdaptiveGroups: {
          count: number;
          dimensions: { edgeResponseStatus: number; clientRequestPath: string };
        }[];
      }[];
    };
  }>(
    token,
    `{ viewer {
      accounts(filter: {accountTag: "${accountId}"}) {
        workersInvocationsAdaptive(limit: 100, filter: {
          scriptName_in: ${JSON.stringify(workers)}, status_neq: "success",
          datetime_geq: "${since}", datetime_leq: "${until}"
        }) { sum { requests errors } dimensions { scriptName status } }
      }
      zones(filter: {zoneTag: "${zone}"}) {
        httpRequestsAdaptiveGroups(limit: 50, orderBy: [count_DESC], filter: {
          edgeResponseStatus_geq: 500, userAgent_neq: "",
          datetime_geq: "${since}", datetime_leq: "${until}"
        }) { count dimensions { edgeResponseStatus clientRequestPath } }
      }
    } }`,
  );
  return {
    exceptions: data.viewer.accounts[0].workersInvocationsAdaptive
      .map(({ sum, dimensions }) => ({
        script: dimensions.scriptName,
        status: dimensions.status,
        ...sum,
      }))
      .sort((a, b) => b.requests - a.requests),
    http5xx: (data.viewer.zones[0]?.httpRequestsAdaptiveGroups ?? []).map(
      ({ count, dimensions }) => ({
        status: dimensions.edgeResponseStatus,
        path: dimensions.clientRequestPath,
        count,
      }),
    ),
  };
}

const eastern = new Intl.DateTimeFormat('en-US', {
  timeZone: 'America/New_York',
  month: 'short',
  day: 'numeric',
  hour: 'numeric',
  minute: '2-digit',
});
const when = (time: number) => `${eastern.format(time)} ET`;
const top = (list: [string, number][], shown = 4) =>
  list
    .slice(0, shown)
    .map(([name, count]) => `${name} (${count})`)
    .join(', ') + (list.length > shown ? `, +${list.length - shown} more` : '');

function printReport(
  groups: ErrorGroup[],
  analytics: Analytics,
  from: number,
  to: number,
  records: number,
  incomplete: string[],
) {
  console.log(`FujiMod errors, ${when(from)} – ${when(to)}: ${records} records`);
  for (const line of incomplete) console.log(`WARNING ${line}`);
  for (const origin of ['browser', 'worker'] as const) {
    const list = groups.filter((group) => group.sample.origin === origin);
    console.log(
      `\n${origin === 'browser' ? 'Visitor browser errors' : 'Worker errors'} (${list.length} kinds)`,
    );
    for (const group of list) {
      const where = top(group.pages, 3);
      console.log(
        `\n${String(group.count).padStart(6)}× in ${group.sessions} page loads · ${when(group.first)} – ${when(group.last)} · ${top(group.kinds, 2)}${where ? ` on ${where}` : ''}`,
      );
      console.log(`        ${group.sample.message.replace(/\s+/g, ' ').slice(0, 300)}`);
      if (group.browsers.length) console.log(`        ${top(group.browsers)}`);
      const frame = group.sample.stack?.split('\n').find((line) => line.trim());
      if (frame) console.log(`        at ${frame.trim().slice(0, 200)}`);
    }
  }
  console.log('\nWorker invocations that did not succeed');
  for (const row of analytics.exceptions)
    console.log(`${String(row.requests).padStart(8)}  ${row.script}  ${row.status}`);
  if (!analytics.exceptions.length) console.log('       none');
  console.log('\nHTTP 5xx answers to visitors');
  for (const row of analytics.http5xx)
    console.log(`${String(row.count).padStart(8)}  ${row.status}  ${row.path}`);
  if (!analytics.http5xx.length) console.log('       none');
}

async function main() {
  const { values } = parseArgs({
    options: {
      hours: { type: 'string', default: String(maxHours) },
      grep: { type: 'string' },
      json: { type: 'boolean', default: false },
    },
  });
  const hours = Number(values.hours);
  if (!(hours > 0 && hours <= maxHours)) throw Error(`--hours must be 1 to ${maxHours}.`);
  const token = cloudflareToken();
  const to = Date.now(),
    from = to - hours * 3600_000;
  const incomplete: string[] = [];
  const [all, analytics] = await Promise.all([
    readErrorLogs(token, from, to, (window, got, total) =>
      incomplete.push(`only ${got} of ${total} records read for ${when(window.from)}`),
    ),
    readAnalytics(token, from, to),
  ]);
  const pattern = values.grep ? new RegExp(values.grep, 'i') : undefined;
  const records = pattern
    ? all.filter((record) =>
        [record.message, record.stack, record.page, record.browser, errorKey(record.message)].some(
          (text) => text && pattern.test(text),
        ),
      )
    : all;
  const groups = groupErrors(records);
  if (values.json) console.log(JSON.stringify({ from, to, incomplete, groups, analytics }, null, 2));
  else printReport(groups, analytics, from, to, records.length, incomplete);
}

if (import.meta.url === `file://${process.argv[1]}`) await main();
