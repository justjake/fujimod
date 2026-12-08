/** Cloudflare credentials for the maintainer scripts: CLOUDFLARE_API_TOKEN when set,
 * otherwise the signed-in Cloudflare CLI's (`cf auth login`) OAuth token. */
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';

/** The FujiMod Cloudflare account (also in each Worker's wrangler.jsonc). */
export const accountId = '1edee8e500839ee3dbf7338f44503075';

function cfToken(): string | undefined {
  const home = homedir();
  const config = [
    join(home, 'Library/Preferences/cloudflare/config/default.json'),
    join(process.env.XDG_CONFIG_HOME ?? join(home, '.config'), 'cloudflare/config/default.json'),
  ].find(existsSync);
  if (!config) return undefined;
  // Refreshes an expired OAuth token before it is read.
  execFileSync('cf', ['auth', 'whoami'], { stdio: 'ignore' });
  const { oauth_token: token } = JSON.parse(readFileSync(config, 'utf8')) as {
    oauth_token?: string;
  };
  return token;
}

export function cloudflareToken(): string {
  const token = process.env.CLOUDFLARE_API_TOKEN || cfToken();
  if (!token) throw Error('Sign in with `cf auth login` or set CLOUDFLARE_API_TOKEN.');
  return token;
}
