declare global {
  interface Window {
    __hydrationDOM: Element | null;
  }
}
import { createServer } from 'node:http';
import { mkdir, readFile, readdir } from 'node:fs/promises';
import { resolve, sep, extname } from 'node:path';
import { chromium, webkit } from 'playwright';
import assert from 'node:assert/strict';
import { siteRoutes } from './prerender.ts';
import { componentHref, isFluidKit } from '../src/docs/sdk-routes.ts';
import { readSdkDocs, sdkDocsPath } from './sdk-docs.ts';
import { manualChapters, manualMenuRows, manualPageAt } from '../src/docs/manual-data.ts';
import { manualMenus, manualPagePath, manualRoot } from '../src/docs/manual-routes.ts';
import { fluidKitPlayground } from '../src/docs/fluid-kit-pages.ts';
import { textPagePath } from '../src/text/routes.ts';
import { errorPages } from '../src/error-pages/routes.ts';
import credits from '../src/text/credits.generated.json' with { type: 'json' };
import type { cycloneDx } from './sbom/bom.ts';
const root = resolve(process.argv[2] || 'dist/client');
// Error pages are served at failing addresses, checked below.
const errorRoutes: string[] = Object.values(errorPages);
const routes = siteRoutes(root).filter((route) => !errorRoutes.includes(route));
const sdk = readSdkDocs(resolve(root, sdkDocsPath));
const references = new Map(sdk?.components.map((component) => [componentHref(component), component]));
const typeTargets = new Map(sdk?.components.flatMap((component) =>
  component.declarations.filter((d) => ['struct', 'enum', 'typedef'].includes(d.kind))
    .map((d) => [d.name, componentHref(component) + '#' + d.name] as const)));
const chapters = manualChapters();
const manualPage = chapters[0]?.pages[0];
assert.ok(manualPage, 'Expected a generated manual page');
const hoverProof = resolve('build/hover-cards');
await mkdir(hoverProof, { recursive: true });
for (const file of await readdir(root, { recursive: true })) {
  assert.ok(
    !/\.glb$|fujimod_simulation|(?:^|[\\/])environments[\\/]/.test(file),
    `Unexpected 3D asset: ${file}`,
  );
}

const server = createServer(async (req, res) => {
  const url = new URL(req.url ?? '/', 'http://test');
  // Like Cloudflare's HTML handling, /safety and /500 serve safety.html and 500.html.
  const htmlRoute =
    textPagePath(url.pathname) ?? errorRoutes.find((route) => route === url.pathname);
  const path = resolve(
    root,
    htmlRoute ? `.${htmlRoute}.html` : '.' + decodeURIComponent(url.pathname),
    !htmlRoute && url.pathname.endsWith('/') ? 'index.html' : '',
  );
  if (!path.startsWith(root + sep)) {
    res.writeHead(403).end();
    return;
  }
  try {
    const bytes = await readFile(path);
    res.setHeader(
      'Content-Type',
      {
        '.html': 'text/html',
        '.js': 'text/javascript',
        '.css': 'text/css',
        '.json': 'application/json',
        '.txt': 'text/plain; charset=utf-8',
        '.wasm': 'application/wasm',
        '.svg': 'image/svg+xml',
        '.png': 'image/png',
        '.webp': 'image/webp',
      }[extname(path)] || 'application/octet-stream',
    );
    res.end(bytes);
  } catch {
    // Like Cloudflare's 404-page handling: missing addresses get 404.html.
    try {
      const page = await readFile(resolve(root, '404.html'));
      res.writeHead(404, { 'Content-Type': 'text/html' }).end(page);
    } catch {
      res.writeHead(404).end();
    }
  }
});
await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
const base = `http://127.0.0.1:${(server.address() as import('node:net').AddressInfo).port}`;
try {
  if (sdk) {
    const checked = new Set<string>();
    for (const component of sdk.components) {
      for (const preview of component.previews) {
        for (const asset of preview.assets) {
          const path = `/${sdkDocsPath}/${component.slug}/${preview.slug}/${asset}`;
          if (checked.has(path)) continue;
          checked.add(path);
          const response = await fetch(base + path, { method: 'HEAD' });
          assert.equal(response.status, 200, `SDK preview asset: ${path}`);
          assert.match(response.headers.get('content-type') ?? '', /^image\/webp\b/, path);
        }
      }
    }
  }
  for (const type of [chromium, webkit]) {
    const browser = await type.launch({ headless: true });
    try {
      const noJs = await browser.newContext({ javaScriptEnabled: false });
      for (const route of routes) {
        const page = await noJs.newPage();
        assert.equal((await page.goto(base + route))?.status(), 200, `Prerender route: ${route}`);
        const component = references.get(route);
        if (component) {
          const declarations = await page.locator('.sdk-declaration').evaluateAll((sections) =>
            sections.map((section) => ({
              id: section.id,
              code: section.querySelector('pre code')?.textContent,
              links: [...section.querySelectorAll('a.sdk-type-link')].map((a) => [a.textContent, a.getAttribute('href')]),
            })));
          assert.equal(new Set(declarations.map((d) => d.id)).size, component.declarations.length);
          for (const [i, symbol] of component.declarations.entries()) {
            const { id, code, links } = declarations[i];
            assert.equal(code, symbol.signature, route + '#' + id);
            if (typeTargets.get(symbol.name) === route + '#' + symbol.name && symbol.kind !== 'function')
              assert.equal(id, symbol.name);
            for (const [name, href] of links) assert.equal(href, typeTargets.get(name!), name!);
            for (const member of symbol.members) {
              for (const name of member.type.match(/[A-Za-z_]\w*/g) ?? []) {
                if (typeTargets.has(name)) assert.ok(links.some(([text]) => text === name), symbol.name + ' references ' + name);
              }
            }
          }
        }
        const header = page.locator('.site-header');
        assert.equal(await header.count(), 1);
        if (route === fluidKitPlayground) {
          assert.equal(
            await page.getByRole('heading', { name: 'Playground', level: 1 }).count(),
            1,
          );
          const cases = page.getByRole('navigation', { name: 'Cases' });
          assert.deepEqual(await cases.locator('strong').allTextContents(), [
            'Blur',
            'Morph',
            'Indicator',
            'Drag',
            'Lift',
            'Layout',
            'Motion',
          ]);
          assert.equal(await cases.getByRole('link').count(), 52);
          assert.equal(
            await cases.locator('a[aria-current]').getAttribute('href'),
            fluidKitPlayground + '#blur-dock',
          );
        }
        if (route === '/docs/fluid-kit/core/') {
          assert.deepEqual(
            await page
              .locator('.fluid-kit-section[id]')
              .evaluateAll((sections) => sections.map((section) => section.id)),
            ['packages', 'spring', 'box', 'clicks', 'react', 'vue', 'svelte', 'contract', 'api'],
          );
        }
        if (route === '/docs/fluid-kit/blur/' && sdk) {
          assert.deepEqual(
            await page
              .locator('.fluid-kit-section[id]')
              .evaluateAll((sections) => sections.map((s) => s.id)),
            [
              'start',
              'entries',
              'classes',
              'layers',
              'customize',
              'colors',
              'theming',
              'tailwind',
              'accessibility',
              'press',
              'groups',
              'edges',
              'components',
              'api',
              'support',
              'limitations',
              'faq',
            ],
          );
          const groups = page.locator('#groups');
          for (const [title, component, preview, upstream] of [
            ['Group: split and dock', 'fluid-glass', 'group-split-and-dock', 'blur-dock'],
            ['Group: stretch', 'fluid-glass', 'group-stretch', 'blur-stretch'],
            ['Group: drops', 'fluid-glass', 'drag-the-drops', 'blur-drops'],
          ]) {
            const example = groups.locator('#' + upstream);
            assert.equal(
              await example.locator('iframe').getAttribute('src'),
              `/docs/sdk/focal/${component}/${preview}/preview.html`,
            );
            assert.equal(await example.getByRole('heading', { name: title }).count(), 1);
            assert.equal(
              new URL((await example.getByRole('link').getAttribute('href')) ?? '').hash,
              '#' + upstream,
            );
          }
        }
        if (route === '/docs/fluid-kit/indicator/' && sdk) {
          const sections = await page
            .locator('.fluid-kit-section[id]')
            .evaluateAll((items) => items.map((item) => item.id));
          assert.deepEqual(sections, [
            'start',
            'examples',
            'triggers',
            'options',
            'api',
            'parts',
            'composition',
            'hook',
            'layout',
            'glass',
            'support',
            'limitations',
          ]);
          for (const [anchor, title, preview] of [
            ['indicator-menu', 'Menu: separator and disabled', 'a-menu-with-a-moving-highlight'],
            ['indicator-tabs', 'Tabs', 'segmented-tabs-with-a-moving-thumb'],
          ]) {
            const example = page.locator('#' + anchor);
            assert.equal(
              await example.locator('iframe').getAttribute('src'),
              `/docs/sdk/focal/fluid-indicator/${preview}/preview.html`,
            );
            assert.equal(await example.getByRole('heading', { name: title }).count(), 1);
            assert.equal(
              new URL((await example.getByRole('link').getAttribute('href')) ?? '').hash,
              '#' + anchor,
            );
          }
        }
        if (route === '/docs/fluid-kit/motion/' && sdk) {
          const sections = await page
            .locator('.fluid-kit-section[id]')
            .evaluateAll((items) => items.map((item) => item.id));
          assert.deepEqual(sections, [
            'start',
            'springs',
            'transitions',
            'css',
            'support',
            'limitations',
            'api',
          ]);
          for (const [section, upstream, focal] of [
            ['springs', 'springs.', 'FOCAL_FLUID_SPRING_'],
            ['transitions', 'transitions.', 'Focal_FluidTransition_'],
          ]) {
            for (const [source, prefix] of [['upstream', upstream], ['focal', focal]]) {
              const names = await page
                .locator(`#${section} .fluid-kit-${source}-copy table tbody tr td:first-child`)
                .allTextContents();
              assert.equal(names.length, 4);
              assert.ok(names.every((name) => name.startsWith(prefix)));
            }
          }
        }
        if (route === '/docs/fluid-kit/text/' && sdk) {
          const sections = await page
            .locator('.fluid-kit-section[id]')
            .evaluateAll((items) => items.map((item) => item.id));
          assert.deepEqual(sections, ['start', 'examples', 'kit', 'notes', 'api']);
          const examples = page.locator('#examples');
          assert.deepEqual(
            await examples
              .locator('iframe')
              .evaluateAll((frames) =>
                frames.map((frame) => [frame.getAttribute('title'), frame.getAttribute('src')]),
              ),
            [
              ['On glass', '/docs/sdk/focal/fluid-text/on-glass/preview.html'],
              ['Tabs with counts', '/docs/sdk/focal/fluid-text/tabs-with-counts/preview.html'],
              ['A total', '/docs/sdk/focal/fluid-text/a-total/preview.html'],
            ],
          );
        }
        if (route === '/docs/fluid-kit/drag/' && sdk) {
          assert.deepEqual(
            await page
              .locator('.fluid-kit-section[id]')
              .evaluateAll((items) => items.map((item) => item.id)),
            [
              'start',
              'examples',
              'snapping',
              'options',
              'api',
              'parts',
              'composition',
              'hook',
              'gesture',
              'scroll',
              'glass',
              'support',
              'limitations',
            ],
          );
          const demos = await page
            .locator('#examples iframe')
            .evaluateAll((frames) =>
              frames.map((frame) => [frame.getAttribute('title'), frame.getAttribute('src')]),
            );
          assert.deepEqual(
            demos,
            [
              ['Snap points', 'card-on-a-three-stop-rail'],
              ['Bounds and rubber', 'ball-in-a-frame'],
              ['Switch', 'wi-fi-switch'],
              ['Sheet with a list', 'a-sheet-with-a-list-inside'],
              ['Nested handles', 'slider-inside-a-draggable-card'],
              ['Swipe actions', 'mail-actions-revealed-by-a-swipe'],
              ['Switches', 'switches-that-follow-the-finger'],
              ['A slider', 'sliders-with-glass-thumbs'],
              ['Picture in picture', 'picture-in-picture-that-snaps-to-corners'],
              ['A sheet between snap points', 'a-sheet-dragged-between-its-snap-points'],
              ['Drag by the handle', 'a-card-dragged-by-its-grabber'],
            ].map(([title, preview]) => [
              title,
              `/docs/sdk/focal/fluid-drag/${preview}/preview.html`,
            ]),
          );
        }
        if (route === '/docs/fluid-kit/morph/' && sdk) {
          const sections = await page
            .locator('.fluid-kit-section[id]')
            .evaluateAll((items) => items.map((item) => item.id));
          assert.deepEqual(sections, [
            'start',
            'examples',
            'match',
            'states',
            'options',
            'api',
            'parts',
            'composition',
            'hook',
            'layout',
            'top-layer',
            'glass',
            'support',
            'limitations',
          ]);
          for (const [section, previews] of [
            [
              'examples',
              [
                'a-button-unfolding-into-a-panel',
                'a-solid-pill-opening-into-glass',
                'share-from-a-glass-toolbar',
                'corner-menu',
                'upward',
                'into-a-field',
                'a-menu-melting-out-of-the-dock',
                'a-glass-toolbar-button-opening-its-menu',
                'squircles',
                'far',
                'edges',
              ],
            ],
            ['match', ['a-sort-pill-moving-into-its-menu']],
            ['states', ['a-player-in-three-states']],
          ] as const) {
            assert.deepEqual(
              await page
                .locator('#' + section + ' iframe')
                .evaluateAll((frames) => frames.map((frame) => frame.getAttribute('src'))),
              previews.map((preview) => '/docs/sdk/focal/fluid-morph/' + preview + '/preview.html'),
            );
          }
        }
        if (route === '/docs/fluid-kit/lift/' && sdk) {
          const sections = await page
            .locator('.fluid-kit-section[id]')
            .evaluateAll((items) => items.map((item) => item.id));
          assert.deepEqual(sections, [
            'start',
            'examples',
            'options',
            'api',
            'parts',
            'composition',
            'hook',
            'how',
            'glass',
            'support',
            'limitations',
          ]);
          const demos = await page
            .locator('#examples iframe')
            .evaluateAll((frames) =>
              frames.map((frame) => [frame.getAttribute('title'), frame.getAttribute('src')]),
            );
          for (const [title, preview] of [
            ['Photos', 'photos-lifted-from-a-grid'],
            ['A message', 'a-message-lifted-with-reactions'],
            ['An app icon', 'an-app-icon-opening-its-menu'],
          ]) {
            assert.deepEqual(
              demos.filter(([name]) => name === title),
              [[title, `/docs/sdk/focal/fluid-lift/${preview}/preview.html`]],
            );
          }
        }
        if (route === '/docs/fluid-kit/layout/' && sdk) {
          assert.deepEqual(
            await page
              .locator('.fluid-kit-section[id]')
              .evaluateAll((items) => items.map((item) => item.id)),
            [
              'start',
              'examples',
              'moving',
              'morph',
              'performance',
              'options',
              'api',
              'parts',
              'composition',
              'hook',
            ],
          );
          for (const [anchor, title, preview] of [
            ['layout-list', 'List: add, remove, shuffle', 'add-remove-and-shuffle-reminders'],
            ['layout-grid', 'Grid filtered', 'grid-filtered'],
            ['layout-accordion', 'Sections that open', 'sections-opening-in-place'],
          ]) {
            const example = page.locator('#' + anchor);
            assert.equal(await example.getByRole('heading', { name: title }).count(), 1);
            assert.equal(
              await example.locator('iframe').getAttribute('src'),
              '/docs/sdk/focal/fluid-layout/' + preview + '/preview.html',
            );
            assert.equal(
              new URL((await example.getByRole('link').getAttribute('href')) ?? '').hash,
              '#' + anchor,
            );
          }
        }
        const manual = manualPageAt(route);
        if (manual) {
          const anchors = await page
            .locator('.manual-feature[id], .manual-page-anchor, .manual-entry')
            .evaluateAll((entries) => entries.map((entry) => entry.id));
          assert.deepEqual(anchors.sort(), manual.sections.map((section) => section.anchor).sort());
          const top = await page
            .locator('.manual-feature > .manual-entry')
            .evaluateAll((rows) => rows.map((row) => '#' + row.id));
          assert.deepEqual(
            await page
              .getByRole('navigation', { name: 'On this page' })
              .getByRole('link')
              .evaluateAll((links) => links.map((link) => (link as HTMLAnchorElement).hash)),
            top,
          );
          for (const section of manual.sections.filter(
            (entry) => entry.title === manual.title && entry.path?.length,
          )) {
            assert.equal(await page.locator(`.manual-entry[id="${section.anchor}"]`).count(), 0);
          }
          assert.deepEqual(
            await page.locator('.manual-feature > .manual-cameras').allTextContents(),
            [
              [...new Set(manual.sections.flatMap((section) => section.cameras))]
                .sort()
                .join(' · '),
            ].filter(Boolean),
          );
        }
        assert.deepEqual(await header.locator('nav a').allTextContents(), [
          'Manual',
          'SDK',
          'Emulator',
          'Safety',
          'Dev Tools',
          'Recovery',
          'GitHub',
          'Discord',
        ]);
        assert.equal(
          await header.getByRole('link', { name: 'Discord' }).getAttribute('href'),
          'https://discord.gg/jWvFPakw7X',
        );
        const title = await page.title();
        const description = await page.locator('meta[name="description"]').getAttribute('content');
        assert.ok(description);
        assert.equal(
          await page.locator('meta[property="og:title"]').getAttribute('content'),
          title,
        );
        assert.equal(
          await page.locator('meta[name="twitter:title"]').getAttribute('content'),
          title,
        );
        for (const selector of [
          'meta[property="og:description"]',
          'meta[name="twitter:description"]',
        ])
          assert.equal(await page.locator(selector).getAttribute('content'), description);
        const canonical = 'https://fujimod.com' + route;
        assert.equal(await page.locator('link[rel="canonical"]').getAttribute('href'), canonical);
        assert.equal(
          await page.locator('meta[property="og:url"]').getAttribute('content'),
          canonical,
        );
        if (route.startsWith('/dev-tools/')) assert.ok(title.startsWith('Dev Tools: '));
        const hasPreview = (await page.locator('meta[property="og:image"]').count()) > 0;
        assert.equal(
          await page.locator('meta[name="twitter:card"]').getAttribute('content'),
          hasPreview ? 'summary_large_image' : 'summary',
        );
        if (route === '/' && hasPreview) {
          const image = await page.locator('meta[property="og:image"]').getAttribute('content');
          assert.ok(image);
          assert.equal(new URL(image).origin, 'https://fujimod.com');
          assert.equal((await noJs.request.get(base + new URL(image).pathname)).status(), 200);
          assert.equal(
            await page.locator('meta[name="twitter:image"]').getAttribute('content'),
            image,
          );
        } else {
          assert.equal(
            await page.locator('meta[property^="og:image"], meta[name^="twitter:image"]').count(),
            0,
          );
        }
        await page.close();
      }
      const safety = await noJs.newPage();
      await safety.goto(base + '/safety');
      const outline = safety.getByRole('navigation', { name: 'On this page' });
      assert.equal(await outline.evaluate((nav) => getComputedStyle(nav).position), 'sticky');
      assert.deepEqual(
        await outline.getByRole('link').allTextContents(),
        await safety.locator('main h2, main h3').allTextContents(),
      );
      const atomicUpdates = outline.getByRole('link', { name: 'Atomic updates' });
      await atomicUpdates.click();
      await safety.waitForURL(base + '/safety#atomic-updates');
      await safety.close();

      const creditsPage = await noJs.newPage();
      await creditsPage.goto(base + '/credits');
      assert.equal(await creditsPage.locator('main h1 + h2').count(), 1);
      const creditHeadings = await creditsPage.locator('main h2[id]').allTextContents();
      assert.ok(creditHeadings.includes('GitHub Contributors'));
      assert.deepEqual(
        await creditsPage
          .getByRole('navigation', { name: 'On this page' })
          .getByRole('link')
          .allTextContents(),
        creditHeadings,
      );
      assert.equal(
        await creditsPage.locator('#github-contributors + ul li').count(),
        credits.contributors.length,
      );
      const contributors = creditsPage.locator('#github-contributors + ul');
      for (const name of ['heytchap', 'chris-rudmin']) {
        assert.equal(
          await contributors.getByRole('link', { name, exact: true }).getAttribute('href'),
          `https://github.com/${name}`,
        );
      }
      const testers = creditsPage.locator('#testing-feedback + ul');
      const jody = testers.getByRole('link', { name: 'jody' });
      assert.equal(await jody.getAttribute('href'), 'https://www.instagram.com/jody_hinterleitner');
      assert.equal(
        await jody.evaluate((node) => getComputedStyle(node).textDecorationLine),
        'underline',
      );
      assert.equal(await testers.locator('li').count(), 2);
      assert.equal(await testers.getByText('anonymous', { exact: true }).count(), 1);
      assert.equal(await testers.getByRole('link', { name: 'anonymous' }).count(), 0);
      assert.equal(
        await creditsPage.locator('.credits-recipes a').count(),
        credits.recipeAuthors.reduce((sum, author) => sum + author.recipes.length, 0),
      );
      const sbom: ReturnType<typeof cycloneDx> = await (
        await noJs.request.get(base + '/sbom.json')
      ).json();
      const licenseDetails = creditsPage.locator('.credits-license-details');
      assert.equal(await licenseDetails.getAttribute('open'), null);
      assert.equal(await creditsPage.locator('.credits-products li').count(), 3);
      await licenseDetails.locator('summary').click();
      assert.ok(await licenseDetails.locator('.credits-components').isVisible());
      assert.equal(
        await licenseDetails
          .locator('.credits-components-scroll')
          .evaluate((node) => getComputedStyle(node).maxHeight),
        '420px',
      );
      const components = creditsPage.locator('.credits-components tbody tr');
      assert.equal(await components.count(), sbom.components.length);
      const sourceUrls = new Set(
        sbom.components.flatMap(({ externalReferences }) =>
          externalReferences
            .filter(({ type }) => type === 'website' || type === 'vcs')
            .map(({ url }) => url),
        ),
      );
      for (const selector of [
        '.credits-products a',
        '.credits-components tbody td:first-child a',
      ]) {
        const links = await creditsPage
          .locator(selector)
          .evaluateAll((nodes) => nodes.map((node) => node.getAttribute('href')));
        assert.deepEqual(new Set(links), sourceUrls);
      }
      const licenseHref = await components
        .first()
        .locator('a[href^="/licenses/"]')
        .getAttribute('href');
      assert.ok(licenseHref);
      const license = await noJs.request.get(base + licenseHref);
      assert.equal(license.status(), 200);
      assert.ok((await license.text()).trim().length > 100);
      await creditsPage.close();

      const releases = await noJs.newPage();
      await releases.goto(base + '/releases');
      const releaseDates = await releases
        .locator('main time')
        .evaluateAll((elements) => elements.map((time) => (time as HTMLTimeElement).dateTime));
      assert.ok(releaseDates.length, 'Expected release history');
      assert.deepEqual(
        releaseDates,
        [...releaseDates].sort((a, b) => b.localeCompare(a)),
      );
      assert.equal(
        await releases.getByRole('navigation', { name: 'On this page' }).getByRole('link').count(),
        releaseDates.length,
      );
      await releases.close();

      const docs = await noJs.newPage();
      await docs.goto(base + manualRoot);
      const sidebar = docs.getByRole('navigation', { name: 'Manual' });
      const outlinePages = docs.locator('.manual-chapters li');
      assert.deepEqual(
        await outlinePages.evaluateAll((items) =>
          items.map((item) => [
            item.querySelector('a')?.getAttribute('href'),
            item.querySelector('span')?.textContent,
          ]),
        ),
        chapters.flatMap((chapter) => chapter.pages.map((link) => [link.href, link.summary])),
      );
      assert.equal(await docs.locator('main video').count(), 0);
      assert.equal(await sidebar.locator('a[href^="/docs/fluid-kit/"]').count(), 0);
      await sidebar.locator(`a[href="${manualPage.href}"]`).click();
      await docs.waitForURL(base + manualPage.href);
      assert.equal(await sidebar.locator('[aria-current="page"]').innerText(), manualPage.title);
      assert.equal(await docs.locator('.manual-introduction ol').count(), 1);
      await sidebar.getByRole('link', { name: 'Menu index' }).click();
      await docs.waitForURL(base + manualMenus);
      assert.equal(await docs.locator('main h1').innerText(), 'Menu index');
      const menuLinks = docs.locator('.manual-menu-tree a');
      assert.deepEqual(
        await menuLinks.evaluateAll((links) =>
          links.map((link) => [link.textContent, link.getAttribute('href')]),
        ),
        manualMenuRows.map((row) => [row.title, `${manualPagePath(row.page)}#${row.anchor}`]),
      );
      const alias = manualMenuRows.find((row) => {
        const section = manualPageAt(manualPagePath(row.page))?.sections.find(
          (entry) => entry.anchor === row.anchor,
        );
        return section?.paths
          ?.slice(1)
          .some((path) => path.join(' › ') === [...row.path, row.title].join(' › '));
      });
      assert.ok(alias, 'Expected a menu row with an alternate path');
      const destination = `${manualPagePath(alias.page)}#${alias.anchor}`;
      await menuLinks
        .and(docs.locator(`a[href="${destination}"]`))
        .last()
        .click();
      await docs.waitForURL(base + destination);
      const paths = await docs.locator(`#${alias.anchor} > .manual-also`).allTextContents();
      assert.ok(paths.includes('Also in ' + alias.path.join(' › ')));
      const ratio = manualMenuRows.find(
        (row) => row.page === 'shape-aspect' && row.title === 'ADD RATIO',
      );
      assert.ok(ratio);
      const ratioDestination = `${manualPagePath(ratio.page)}#${ratio.anchor}`;
      await docs.goto(base + manualMenus);
      await docs.locator(`.manual-menu-tree a[href="${ratioDestination}"]`).click();
      await docs.waitForURL(base + ratioDestination);
      const nestedRatio = docs.locator(`#${ratio.anchor}.manual-subentry`);
      assert.equal(await nestedRatio.locator('h3 > a').innerText(), 'ADD RATIO');
      assert.equal(await nestedRatio.evaluate((row) => row.matches(':target')), true);
      assert.equal(
        await docs.locator('.manual-page-path').innerText(),
        'SHOOTING MENU › SHAPE & ASPECT',
      );
      const updatePath = manualPagePath('check-for-updates');
      const updates = manualPageAt(updatePath)!;
      const ownUpdate = updates.sections.find((entry) => entry.title === updates.title)!;
      await docs.goto(`${base}${updatePath}#${ownUpdate.anchor}`);
      assert.equal(await docs.locator('.manual-feature:target h1 > a').innerText(), updates.title);
      assert.ok(
        !(await docs.locator('.manual-introduction').innerText()).includes(ownUpdate.summary!),
      );
      assert.deepEqual(
        await docs
          .getByRole('navigation', { name: 'On this page' })
          .getByRole('link')
          .allTextContents(),
        ['CHECK AGAIN', 'CONNECT WI-FI', 'DOWNLOAD', 'RESTART TO UPDATE'],
      );
      const directory = docs.getByRole('navigation', { name: 'SDK', exact: true });
      await docs.getByRole('navigation', { name: 'Pages' }).getByRole('link', { name: 'SDK', exact: true }).click();
      await docs.waitForURL(base + '/docs/');
      await directory.getByRole('link', { name: 'FocalUI', exact: true }).click();
      await docs.waitForURL(base + '/docs/sdk/focal/');
      assert.equal(await directory.locator('[aria-current="page"]').innerText(), 'FocalUI');
      const pageLinks = directory.locator('a:not([href*="#"])');
      const sdkPaths = await pageLinks.evaluateAll((links) => links.map((link) => link.getAttribute('href')));
      await directory.getByRole('link', { name: 'Liquid Blur', exact: true }).click();
      await docs.waitForURL(base + '/docs/fluid-kit/blur/');
      assert.deepEqual(await pageLinks.evaluateAll((links) => links.map((link) => link.getAttribute('href'))), sdkPaths);
      assert.equal(await directory.getByRole('link', { name: 'Liquid Blur', exact: true }).getAttribute('aria-current'), 'page');
      await directory.getByRole('link', { name: 'FocalUI', exact: true }).click();
      await docs.waitForURL(base + '/docs/sdk/focal/');
      if (sdk) {
        assert.equal(await docs.locator('main a[href^="/docs/fluid-kit/api/"]').count(), 0);
        await docs.goto(base + '/docs/fluid-kit/');
        const libraryLinks = docs.locator('article a[href^="/docs/fluid-kit/api/"]');
        assert.deepEqual((await libraryLinks.evaluateAll((links) =>
          links.map((link) => link.getAttribute('href')))).sort(),
          sdk.components.filter(isFluidKit).map(componentHref).sort());
        for (const component of sdk.components) {
          const path = componentHref(component);
          const html = await readFile(resolve(root, path.slice(1), 'index.html'), 'utf8');
          assert.ok(html.includes('class="sdk-component"'), path);
          for (const preview of component.previews) {
            assert.ok(html.includes(preview.page), preview.page);
            assert.equal((await noJs.request.head(base + preview.page)).status(), 200);
          }
        }
      }
      await docs.close();
      assert.equal((await noJs.request.get(base + '/setup/')).status(), 404);
      for (const [route, text] of [
        ['/', 'Jake'],
        ['/dev-tools/', 'Dev Tools'],
        ['/bug/', undefined],
      ]) {
        const page = await noJs.newPage();
        const response = await page.goto(base + route);
        assert.equal(response!.status(), 200);
        if (route === '/')
          assert.equal(
            await page.getByRole('article', { name: 'A note from Jake' }).count(),
            1,
            `${type.name()} /: personal note`,
          );
        if (text)
          assert.ok(
            (await page.locator('body').innerText()).includes(text),
            `${type.name()} ${route}: static content`,
          );
        else {
          assert.equal(await page.locator('.shell.bug-report').count(), 1);
          assert.equal(await page.getByRole('img', { name: 'Fujimod', exact: true }).count(), 1);
        }
        if (route === '/') {
          assert.equal(await page.locator('#workspace').count(), 1);
          assert.equal(await page.locator('#simulation-canvas,#view-3d,#view-lcd').count(), 0);
          assert.equal(await page.locator('#lcd-source').isVisible(), false);
          assert.equal(await page.locator('#idle-cameras').count(), 0);
          assert.equal(
            await page.getByRole('button', { name: 'New camera', exact: true }).count(),
            0,
          );
          assert.equal(await page.locator('#camera-table').count(), 1);
          assert.equal(await page.locator('header .site-nav').count(), 1);
          assert.equal(await page.locator('.release-personal-note').count(), 1);
          assert.equal(await page.locator('.home-reel').count(), 3);
          assert.equal(await page.locator('.home-download').count(), 1);
          assert.equal(
            await page
              .locator('.release-showcase,.release-highlight,.release-bodies,#quickstart')
              .count(),
            0,
          );
        }
        await page.close();
      }
      await noJs.close();
      const touch = await browser.newContext({
        viewport: { width: 390, height: 844 },
        hasTouch: true,
        isMobile: true,
      });
      const touchPage = await touch.newPage();
      await touchPage.goto(base + '/');
      await touchPage.waitForFunction(
        () => performance.getEntriesByName('camera-catalog-ready').length > 0,
      );
      const trigger = touchPage.locator('.home-reels .manual-feature-link').first();
      await trigger.tap();
      await touchPage.locator('.catalog-card.on').waitFor();
      await touchPage.screenshot({ path: resolve(hoverProof, `${type.name()}-touch.png`) });
      await touchPage.touchscreen.tap(4, 4);
      await touchPage.locator('.catalog-card.on').waitFor({ state: 'detached' });
      if (sdk) {
        await touchPage.goto(base + '/docs/sdk/focal/');
        const contents = touchPage.getByRole('navigation', { name: 'SDK', exact: true });
        const trigger = touchPage.getByRole('button', { name: 'Contents', exact: true });
        await trigger.tap();
        await contents.getByRole('button', { name: 'Close contents' }).tap();
        assert.equal(await contents.isVisible(), false);
        await trigger.tap();
        await contents.getByRole('link', { name: 'Jump to Fluid Kit' }).tap();
        await contents.locator('a[href="/docs/fluid-kit/text/"]').tap();
        await touchPage.waitForURL(base + '/docs/fluid-kit/text/');
        await touchPage.goto(base + '/docs/fluid-kit/text/#a-total');
        const total = touchPage.locator('#a-total figure');
        const original = await total.locator('iframe').elementHandle();
        assert.ok(original);
        await total.getByRole('tab', { name: 'Svelte', exact: true }).click();
        assert.match(await total.locator('.sdk-preview-source code').innerText(), /from "torph\/svelte"/);
        assert.equal(await total.locator('iframe').isVisible(), false);
        await total.getByRole('tab', { name: 'Preview', exact: true }).click();
        assert.ok(await total.locator('iframe').evaluate((frame, previous) => frame === previous, original));
        await original.dispose();
        await touchPage.goto(base + fluidKitPlayground + '#layout-pill');
        const layoutCase = touchPage.locator('#layout-pill iframe');
        await layoutCase.scrollIntoViewIfNeeded();
        await layoutCase
          .contentFrame()
          .locator('#status[data-state="ready"]')
          .waitFor({ state: 'attached' });
        const picker = touchPage.locator('.fluid-kit-case-picker');
        const openPicker = async () => {
          if (!(await picker.evaluate((el) => el.hasAttribute('open'))))
            await picker.locator('summary').click();
        };
        await openPicker();
        assert.equal(
          await picker.locator('a[aria-current]').getAttribute('href'),
          fluidKitPlayground + '#layout-pill',
        );
        const search = picker.getByRole('searchbox');
        await search.fill('no such case');
        await picker.getByText('No case matches.').waitFor();
        await search.fill('motion');
        await picker.locator('a[href$="#motion-glass"]').click();
        await touchPage.waitForURL(base + fluidKitPlayground + '#motion-glass');
        const motionCase = touchPage.locator('#motion-glass iframe');
        await motionCase.scrollIntoViewIfNeeded();
        await motionCase
          .contentFrame()
          .locator('#status[data-state="ready"]')
          .waitFor({ state: 'attached' });
        assert.equal(await touchPage.locator('.fluid-kit-playground iframe').count(), 1);
        const motionFrame = motionCase.contentFrame();
        await motionFrame.locator('#status').evaluate((status) => {
          status.setAttribute('data-before-loss', '');
          const gl = document.querySelector('canvas')?.getContext('webgl');
          const extension = gl?.getExtension('WEBGL_lose_context');
          if (!extension) throw new Error('Preview context loss is unavailable.');
          extension.loseContext();
        });
        await motionFrame.locator('#status[data-state="ready"]:not([data-before-loss])').waitFor({
          state: 'attached',
        });
        await touchPage.goBack();
        await layoutCase.waitFor();
        await openPicker();
        await search.fill('');
        assert.equal(
          await picker.locator('a[aria-current]').getAttribute('href'),
          fluidKitPlayground + '#layout-pill',
        );

        await touchPage.goto(base + '/docs/fluid-kit/lift/#examples');
        const demo = touchPage.locator('iframe[title="A message"]');
        await demo.scrollIntoViewIfNeeded();
        const frame = demo.contentFrame();
        await frame.locator('#status[data-state="ready"]').waitFor({ state: 'attached' });
        const canvas = frame.locator('canvas');
        const box = await canvas.boundingBox();
        const element = await canvas.elementHandle();
        const preview = await element.ownerFrame();
        assert.ok(box && preview);
        const sample = (node: Element) => {
          const canvas = node as HTMLCanvasElement;
          const gl = canvas.getContext('webgl');
          if (!gl) throw new Error('Lift preview has no WebGL context');
          const pixel = new Uint8Array(4);
          gl.readPixels(8, canvas.height - 9, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
          return pixel[0];
        };
        const idleRed = await element.evaluate(sample);
        assert.ok(idleRed > 50, 'Lift photo backdrop renders');
        await touchPage.mouse.move(
          box.x + (box.width * 164) / 440,
          box.y + (box.height * 152) / 400,
        );
        await touchPage.mouse.down();
        // Idle geometry can stay unchanged for the entire hold; the scrim must appear before up.
        await preview.waitForFunction(
          ({ canvas, threshold }) => {
            const gl = canvas.getContext('webgl');
            if (!gl) return false;
            const pixel = new Uint8Array(4);
            gl.readPixels(8, canvas.height - 9, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, pixel);
            return pixel[0] < threshold;
          },
          {
            canvas: element as import('playwright').ElementHandle<HTMLCanvasElement>,
            threshold: idleRed - 12,
          },
          { timeout: 5000 },
        );
        await touchPage.mouse.up();
      }
      await touch.close();
      const context = await browser.newContext();
      const preview = await context.newPage();
      await preview.setViewportSize({ width: 650, height: 800 });
      const previewErrors: string[] = [];
      preview.on('pageerror', (error) => previewErrors.push(error.message));
      preview.on('console', (message) => {
        if (message.type() === 'error') previewErrors.push(message.text());
      });
      await preview.addInitScript(() => {
        // The browser dispatches ResizeObserver loop warnings as window errors without a stack.
        window.addEventListener('error', (event) => {
          if (event.message.startsWith('ResizeObserver loop')) console.error(event.message);
        });
      });
      await preview.goto(base + '/features/custom-settings-editor/');
      const waitForFit = () =>
        preview.waitForFunction(() => {
          const screen = document.querySelector('.fm-screen');
          const frame = screen?.closest('.film-editor-compare-screen');
          return (
            screen &&
            frame &&
            Math.abs(screen.getBoundingClientRect().width - frame.clientWidth) < 1
          );
        });
      await waitForFit();
      const actualSize = preview.getByRole('button', { name: 'Actual size' });
      await actualSize.click();
      await preview.waitForFunction(
        () => (document.querySelector('.fm-screen')?.getBoundingClientRect().width ?? 720) < 300,
      );
      await actualSize.click();
      await waitForFit();
      await preview.setViewportSize({ width: 390, height: 800 });
      await waitForFit();
      assert.equal(await preview.getByRole('button', { name: 'Try again' }).count(), 0);
      assert.deepEqual(previewErrors, [], `${type.name()} custom settings preview errors`);
      await preview.close();
      const page = await context.newPage();
      const runtimeRequests: string[] = [],
        workers: string[] = [];
      page.on('worker', (worker) => workers.push(worker.url()));
      page.on('request', (request) => {
        if (/\/runtime\/(?!catalog\.json)|default-scene|wasm-worker/.test(request.url()))
          runtimeRequests.push(request.url());
      });
      const errors: string[] = [],
        diagnostics: string[] = [];
      page.on('pageerror', (error) => errors.push(error.message));
      page.on('console', (msg) => {
        if (/hydration|unclaimed|\[[A-Z_]+\]/i.test(msg.text())) diagnostics.push(msg.text());
      });
      // Browser extensions add nodes to <head> while it is parsed; hydration must not walk it.
      await page.addInitScript(() => {
        new MutationObserver((_, observer) => {
          if (!document.head) return;
          document.head.prepend(document.createElement('style'));
          observer.disconnect();
        }).observe(document, { childList: true, subtree: true });
      });
      // The static-host test exercises hydration/UI; firmware execution has its own real-runtime gate.
      await page.addInitScript(() => {
        window.__hydrationDOM = null;
        document.addEventListener('DOMContentLoaded', () => {
          window.__hydrationDOM = document.querySelector('#workspace');
        });
      });
      const missing = await page.goto(base + '/docs/no-such-page/');
      assert.equal(missing?.status(), 404);
      await page.getByRole('heading', { name: 'Page not found' }).waitFor();
      for (const [route, heading] of [
        ['/500', 'Something went wrong'],
        ['/503', 'Temporarily unavailable'],
      ]) {
        await page.goto(base + route);
        await page.getByRole('heading', { name: heading }).waitFor();
        await page.getByRole('button', { name: 'Try again' }).waitFor();
      }
      await page.goto(base + '/');
      try {
        await page.locator('#viewer-tools[data-ready="true"]').waitFor({ state: 'attached' });
      } catch (error) {
        console.log(type.name(), { errors, diagnostics });
        console.log(
          await page.evaluate(() => ({
            body: document.body.innerText,
            scripts: [...document.scripts].map((script) => ({
              src: script.src,
              type: script.type,
            })),
            feedback: document.querySelector('#feedback-open')?.outerHTML,
          })),
        );
        throw error;
      }
      assert.deepEqual(runtimeRequests, [], 'The idle homepage must not download the emulator');
      assert.deepEqual(workers, [], 'The idle homepage must not create an emulator worker');
      assert.equal(await page.locator('#workspace').count(), 1);
      assert.ok(
        await page.evaluate(() => window.__hydrationDOM === document.querySelector('#workspace')),
        'hydrate existing homepage nodes',
      );
      assert.equal(await page.locator('header .site-nav').count(), 1);
      assert.equal(await page.locator('.release-personal-note').count(), 1);
      assert.equal(await page.locator('h1').count(), 0);
      assert.equal(await page.locator('.home-download').count(), 1);
      assert.equal(
        await page
          .locator('.release-showcase,.release-highlight,.release-bodies,#quickstart')
          .count(),
        0,
      );
      await page.locator('.home-reels .manual-feature-link').first().focus();
      await page.locator('.catalog-card.on').waitFor();
      await page.keyboard.press('Escape');
      await page.locator('.catalog-card.on').waitFor({ state: 'detached' });
      const desktopTrigger = page.locator('.home-reels .manual-feature-link').first();
      await desktopTrigger.hover();
      await page.locator('.catalog-card.on').waitFor();
      await page.mouse.move(0, 0);
      await page.locator('.catalog-card.on').waitFor({ state: 'detached' });

      // Keyboard focus takes over even if a pointer leave already scheduled dismissal.
      await desktopTrigger.blur();
      await desktopTrigger.hover();
      await page.locator('.catalog-card.on').waitFor();
      await page.mouse.move(0, 0);
      await desktopTrigger.focus();
      await page.evaluate(() => new Promise<void>((resolve) => setTimeout(resolve, 300)));
      assert.equal(await page.locator('.catalog-card.on').count(), 1);
      await page.keyboard.press('Escape');
      await page.locator('.catalog-card.on').waitFor({ state: 'detached' });
      // The idle homepage has no camera bar; feedback opens from its URL.
      await page.goto(base + '/?feedback');
      await page.locator('#feedback-dialog[open]').waitFor();
      assert.equal(
        await page.locator('#feedback-dialog').evaluate((node) => (node as HTMLDialogElement).open),
        true,
      );
      await page.locator('#feedback-description').fill('Static hydration check');
      await page.locator('#feedback-dialog button[value="cancel"]').click();
      assert.equal(
        await page.locator('#feedback-dialog').evaluate((node) => (node as HTMLDialogElement).open),
        false,
      );
      await page.goto(base + '/dev-tools/');
      const connect = page.getByRole('button', { name: 'Connect camera', exact: true });
      await connect.waitFor();
      assert.equal(await connect.isEnabled(), await page.evaluate(() => 'usb' in navigator));
      await page.getByRole('button', { name: 'Show instructions', exact: true }).click();
      await page.waitForURL(base + '/dev-tools/service/');
      await page.goto(base + '/bug/');
      const description = page.getByRole('textbox', { name: 'What happened?' });
      await description.fill('Static bug report');
      await page
        .getByRole('combobox', { name: 'Contact for updates (optional)' })
        .selectOption('GitHub');
      await page.getByRole('textbox', { name: 'GitHub handle' }).waitFor();
      assert.equal(await description.inputValue(), 'Static bug report');
      assert.equal(
        await page.getByRole('checkbox', { name: 'Share contact info publicly' }).isChecked(),
        false,
      );
      assert.equal(
        await page.getByRole('checkbox', { name: 'Share uploaded files publicly' }).isChecked(),
        false,
      );
      await page.getByRole('button', { name: 'Windows', exact: true }).click();
      await page.getByText('File Explorer → This PC → your SD card', { exact: true }).waitFor();
      await page.goto(base + '/bug/?qr#invalid-report');
      await page
        .getByRole('alert')
        .filter({ hasText: 'This link has no valid camera report.' })
        .waitFor();
      assert.equal(await page.locator('meta[name="fujimod-local-reports"]').count(), 0);
      await page.goto(base + manualRoot);
      const search = page.getByRole('combobox', { name: 'Search the manual' });
      await search.fill('zzzzzzzz');
      await page
        .getByRole('listbox', { name: 'Search the manual' })
        .getByText('No results')
        .waitFor();
      await search.fill(manualPage.title);
      await page.locator(`#manual-search-results a[href="${manualPage.href}"]`).first().click();
      await page.waitForURL(base + manualPage.href);
      assert.deepEqual(errors, [], `${type.name()} page errors`);
      assert.deepEqual(diagnostics, [], `${type.name()} hydration/reactivity diagnostics`);
      // A page whose code fails to load, as after a deployment replaces it,
      // shows Something went wrong instead of a blank page.
      await page.route(/\/assets\/Credits-[^/]+\.js$/, (route) => route.abort());
      await page.goto(base + '/credits');
      await page.getByRole('heading', { name: 'Something went wrong' }).waitFor();
      assert.deepEqual(await page.locator('h1').allInnerTexts(), ['Something went wrong']);
      await context.close();
      console.log(
        `${type.name()}: three static pages, existing-node hydration, features and feedback passed`,
      );
    } finally {
      await browser.close();
    }
  }
} finally {
  await new Promise<void>((done) => server.close(() => done()));
}
