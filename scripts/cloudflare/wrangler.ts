/** Run the sharing Worker's pinned Wrangler. Without CLOUDFLARE_API_TOKEN, it uses
 * the signed-in Cloudflare CLI (`cf auth login`) OAuth token, so Wrangler needs no
 * separate login or API token. */
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { cloudflareToken } from './auth.ts';

const wrangler = fileURLToPath(
  new URL('../../apps/usb-sharing/node_modules/.bin/wrangler', import.meta.url),
);

const env: NodeJS.ProcessEnv = {
  ...process.env,
  WRANGLER_SEND_METRICS: 'false',
  CLOUDFLARE_API_TOKEN: cloudflareToken(),
};
const result = spawnSync(wrangler, process.argv.slice(2), { stdio: 'inherit', env });
process.exit(result.status ?? 1);
