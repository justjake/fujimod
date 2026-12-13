import { releasePageTag } from '../src/patch/releases.ts';
import { bodyPages, bodyAt } from '../src/bodies/routes.ts';
import { access, mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { Wizard, toolPath } from '../src/dev-tools/routes.ts';
import { cameraIconsRoot, componentHref } from '../src/docs/sdk-routes.ts';
import { readSdkDocs, sdkDocsPath } from './sdk-docs.ts';
import { manualRoutes } from '../src/docs/manual-data.ts';
import {
  fluidKitPagePath,
  fluidKitPages,
  fluidKitPlayground,
  fluidKitRoot,
} from '../src/docs/fluid-kit-pages.ts';
import { isManualPath } from '../src/docs/manual-routes.ts';
import { textPagePath, textPages } from '../src/text/routes.ts';
import { errorPages } from '../src/error-pages/routes.ts';
const tools = Object.values(Wizard).map(toolPath);
export function siteRoutes(client: string) {
  const components = readSdkDocs(resolve(client, sdkDocsPath))?.components ?? [];
  return [
    '/',
    '/dev-tools/',
    ...tools,
    '/bug/',
    '/recovery/',
    '/releases/latest/',
    '/device/',
    ...Object.keys(textPages),
    ...manualRoutes(),
    ...bodyPages.map((body) => body.path),
    '/docs/',
    cameraIconsRoot,
    // Cloudflare serves 404.html for every address without a page; the
    // Worker serves these pages for failed browser requests.
    ...Object.values(errorPages),
    '/docs/design/',
    '/docs/design/custom-settings-layers/',
    '/docs/design/custom-settings-editor/',
    '/docs/design/app/',
    '/docs/design/kit/',
    '/features/custom-settings-editor/',
    '/features/playback/',
    fluidKitRoot,
    fluidKitPlayground,
    ...fluidKitPages.map((page) => fluidKitPagePath(page.slug)),
    `/${sdkDocsPath}/`,
    ...components.map(componentHref),
  ];
}
/** Render through start mode's production handler, using the same entries as dev and hydration. */
export async function prerender(output = 'dist') {
  process.env.FUJIMOD_PRERENDER_OUTPUT = resolve(output);
  const { handleRequest } = await import(pathToFileURL(resolve(output, 'server/server.js')).href);
  const routes = siteRoutes(resolve(output, 'client'));
  for (const route of routes) {
    const response = await handleRequest(
      new Request(`https://prerender.invalid${route}`, { headers: { accept: 'text/html' } }),
      { renderMode: 'async' },
    );
    if (!response.ok) throw Error(`Prerender ${route}: HTTP ${response.status}`);
    const html = await response.text();
    // Follow the history that this build actually rendered, without fetching the list twice.
    if (route === '/releases') {
      for (const [, href] of html.matchAll(/href="(\/releases\/[^/"]+\/)"/g)) {
        if (releasePageTag(href) && !routes.includes(href)) routes.push(href);
      }
    }
    const body = bodyAt(route);
    const expected = releasePageTag(route)
      ? 'class="release-page"'
      : route === '/releases'
        ? 'class="releases-page"'
        : body
          ? 'data-body="' + body.model + '"'
          : textPagePath(route)
            ? 'class="text-page'
            : isManualPath(route)
              ? 'class="shell manual"'
              : route.startsWith('/docs/sdk/') || route.startsWith(fluidKitRoot)
                ? 'class="shell sdk-docs"'
                : tools.includes(route)
                  ? 'Dev Tools'
                  : {
                      '/': 'id="workspace"',
                      '/dev-tools/': 'Dev Tools',
                      '/bug/': 'class="shell bug-report"',
                      '/recovery/': 'class="shell recovery"',
                      '/device/': 'class="shell device"',
                      '/docs/': 'class="shell docs-overview"',
                      '/404': 'data-status="404"',
                      '/500': 'data-status="500"',
                      '/503': 'data-status="503"',
                      '/docs/design/': 'class="shell design-index"',
                      '/docs/design/custom-settings-layers/': 'class="shell layer-study"',
                      '/docs/design/custom-settings-editor/': 'class="shell design-page"',
                      '/docs/design/app/': 'class="shell companion-design"',
                      '/docs/design/kit/': 'class="shell design-page"',
                      '/features/custom-settings-editor/': 'class="feature-page"',
                      '/features/playback/': 'class="feature-page playback-page"',
                    }[route];
    if (
      !html.includes('class="site-header"') ||
      !html.includes(expected) ||
      !/<script[^>]+type="module"/.test(html)
    )
      throw Error(`Prerender ${route}: missing content or hydration entry`);
    for (const [, asset] of html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)) {
      try {
        const pathname = new URL(asset, 'https://prerender.invalid').pathname;
        await access(resolve(output, 'client', decodeURIComponent(pathname).slice(1)));
      } catch {
        throw Error(`Prerender ${route}: missing client asset ${asset}`);
      }
    }
    const directory = resolve(output, 'client', route.endsWith('/') ? route.slice(1) : '');
    await mkdir(directory, { recursive: true });
    await writeFile(
      resolve(directory, route.endsWith('/') ? 'index.html' : route.slice(1) + '.html'),
      '<!doctype html>' + html.replace(/^<!doctype html>/i, ''),
    );
    console.log(`Prerendered ${route}`);
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href)
  await prerender(process.argv[2]);
