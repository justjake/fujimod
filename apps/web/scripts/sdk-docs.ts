import { copyFileSync, existsSync, mkdirSync, readFileSync, realpathSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import type { Plugin } from 'vite';
import type { FocalSdkDocs } from '../src/docs/sdk-data.ts';
import { focalGroups } from '../src/docs/focal-groups.ts';
import {
  cameraIconsRoot,
  componentHref,
  focalRoot,
  fluidKitRoot,
  isFluidKit,
} from '../src/docs/sdk-routes.ts';
import {
  fluidKitPages,
  fluidKitPagePath,
  fluidKitPlayground,
} from '../src/docs/fluid-kit-pages.ts';
import type { SdkLibrary } from '../src/docs/sdk-directory.ts';
import { staticFiles } from './local-review-files.ts';

export const sdkDocsPath = 'docs/sdk/focal';
export const sdkDocsManifest = 'manifest.json';

const slug = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
const previewAssets = [
  'preview.html',
  'preview.page.js',
  'preview.wasm',
  'preview.wasm.js',
  'focal-runtime.js',
  'web_glyphs.js',
];
const backdropAssets = new Set([
  'preview-initial.webp',
  'preview-aurora.webp',
  'preview-aurora-dark.webp',
]);

export function parseSdkDocs(json: string): FocalSdkDocs {
  const docs = JSON.parse(json) as FocalSdkDocs | null;
  if (docs?.schema !== 1 || !Array.isArray(docs.components))
    throw Error('FocalUI SDK docs have an unknown schema.');
  if (
    docs.sharedAssets !== undefined &&
    (!Array.isArray(docs.sharedAssets) ||
      docs.sharedAssets.length !== 2 ||
      !docs.sharedAssets.includes('inter-latin-standard-normal.woff2') ||
      !docs.sharedAssets.includes('inter-LICENSE.txt'))
  )
    throw Error('Invalid shared SDK font assets.');
  const components = new Set<string>();
  for (const component of docs.components) {
    if (
      typeof component?.slug !== 'string' ||
      !slug.test(component.slug) ||
      components.has(component.slug) ||
      !Array.isArray(component.declarations) ||
      !Array.isArray(component.previews)
    )
      throw Error('Invalid FocalUI SDK component.');
    components.add(component.slug);
    const previews = new Set<string>();
    for (const preview of component.previews) {
      if (
        typeof preview?.slug !== 'string' ||
        !slug.test(preview.slug) ||
        previews.has(preview.slug) ||
        preview.page !== `/${sdkDocsPath}/${component.slug}/${preview.slug}/preview.html` ||
        (preview.assets !== undefined &&
          (!Array.isArray(preview.assets) ||
            preview.assets.length !== 3 ||
            preview.assets.some(
              (asset: unknown) => typeof asset !== 'string' || !backdropAssets.has(asset),
            ) ||
            new Set(preview.assets).size !== preview.assets.length)) ||
        (preview.photo !== undefined && typeof preview.photo !== 'boolean')
      )
        throw Error(`Invalid FocalUI SDK preview: ${component.slug}`);
      previews.add(preview.slug);
    }
  }
  return docs;
}

export function sdkDocsFiles(docs: FocalSdkDocs): string[] {
  return [
    sdkDocsManifest,
    ...(docs.sharedAssets ?? []),
    ...docs.components.flatMap((component) =>
      component.previews.flatMap((preview) => {
        const names = [...previewAssets, ...(preview.assets ?? [])];
        return names.map((name) => `${component.slug}/${preview.slug}/${name}`);
      }),
    ),
  ];
}

export function readSdkDocs(directory: string): FocalSdkDocs | undefined {
  const manifest = resolve(directory, sdkDocsManifest);
  if (existsSync(manifest)) return parseSdkDocs(readFileSync(manifest, 'utf8'));
}

export function siteSdkDocs(configured: string | undefined): Plugin {
  let directory: string | undefined;
  let files = new Set<string>();
  return {
    name: 'site-sdk-docs',
    config() {
      const staged = resolve('public', sdkDocsPath);
      const source = configured ?? staged;
      const docs = readSdkDocs(source);
      if (configured && !docs) throw Error(`FUJIMOD_SDK_DOCS has no ${sdkDocsManifest}: ${source}`);
      if (docs) {
        directory = realpathSync(source);
        files = new Set(sdkDocsFiles(docs));
      }
      const components = docs?.components ?? [];
      const link = (entry: (typeof components)[number]) => ({
        title: entry.title,
        href: componentHref(entry),
      });
      const api = components.filter(isFluidKit).map(link);
      const directoryEntries: SdkLibrary[] = [
        {
          library: { id: 'sdk-focal', title: 'FocalUI', href: focalRoot },
          description:
            'Declarative multi-touch UI framework inspired by SwiftUI and rendered on the GPU.',
          chapters: focalGroups(components.filter((entry) => !isFluidKit(entry))).map((group) => ({
            title: group.title,
            pages: group.components.map(link),
          })),
        },
        {
          library: { id: 'sdk-fluid-kit', title: 'Fluid Kit', href: fluidKitRoot },
          description: 'Glass, gesture, and motion components built on FocalUI.',
          chapters: [
            { title: 'Examples', pages: [{ title: 'Playground', href: fluidKitPlayground }] },
            {
              title: 'Guides',
              pages: fluidKitPages.map((page) => ({
                title: page.title,
                href: fluidKitPagePath(page.slug),
              })),
            },
            ...(api.length ? [{ title: 'C API', pages: api }] : []),
          ],
        },
        {
          library: { id: 'sdk-camera-icons', title: 'Camera Icons', href: cameraIconsRoot },
          description: 'SVG artwork and design guidance for camera menus.',
          chapters: [],
        },
      ];
      return {
        define: {
          __FUJIMOD_FOCAL_COMPONENTS__: JSON.stringify(components),
          __FUJIMOD_SDK_DIRECTORY__: JSON.stringify(directoryEntries),
        },
      };
    },
    configureServer(server) {
      if (!directory) return;
      const source = directory;
      // The manifest supplies both the compiled component catalog and the asset routes.
      const manifest = resolve(source, sdkDocsManifest);
      server.watcher.add(manifest);
      server.watcher.on('all', (event, path) => {
        if ((event === 'change' || event === 'add') && resolve(path) === manifest)
          void server.restart();
      });
      const allowed = new Set([...files].map((name) => resolve(source, name)));
      server.middlewares.use(staticFiles(source, `/${sdkDocsPath}/`, (path) => allowed.has(path)));
    },
    writeBundle(options) {
      if (this.environment.name !== 'client' || !directory || !options.dir) return;
      const destination = resolve(options.dir, sdkDocsPath);
      for (const name of files) {
        const target = resolve(destination, name);
        mkdirSync(dirname(target), { recursive: true });
        copyFileSync(resolve(directory, name), target);
      }
    },
  };
}
