import { releasePageTag, releasePath } from './patch/releases';
import { bodyAt } from './bodies/routes.ts';
import { fluidKitPageAt, fluidKitPlayground, fluidKitRoot } from './docs/fluid-kit-pages';
import { cameraIconsRoot, componentHref, isFluidKit } from './docs/sdk-routes';
import { focalComponents } from './docs/sdk-data';
import { isManualPath } from './docs/manual-routes';
import { textPagePath, textPages } from './text/routes';
import { siteOrigin } from './site-origin';

// The head is rendered on the server. Keep the manual data out of the shared client entry.
const manualPageTitle = import.meta.env.SSR
  ? (await import('./docs/manual-data')).manualPageTitle
  : undefined;

const pages = {
  [cameraIconsRoot]: {
    title: 'Camera Icons · SDK · FujiMod',
    description: 'SVG camera menu icons, palette previews, and drawing guidelines.',
  },
  '/404/': {
    title: 'Page not found · Fujimod',
    description: 'There is no Fujimod page at this address.',
  },
  '/500/': {
    title: 'Something went wrong · Fujimod',
    description: 'This Fujimod page failed to load.',
  },
  '/503/': {
    title: 'Temporarily unavailable · Fujimod',
    description: 'This Fujimod page is temporarily unavailable.',
  },
  '/': {
    title: 'Fujimod',
    description:
      'New films, film effects and more control for Fujifilm X70, X-E2S and X-E2. Includes 255 custom settings on X70 and SD boot v2. Features vary by camera.',
  },
  '/dev-tools/': {
    title: 'Dev Tools: Camera console',
    description:
      'Connect your Fujifilm camera over USB to inspect logs, collect bug reports, and help expand camera support.',
  },
  '/dev-tools/disable/': {
    title: 'Dev Tools: Leave debug mode',
    description:
      'Turn off USB debugging and restore ordinary USB file transfer after restarting your camera.',
  },
  '/dev-tools/service/': {
    title: 'Dev Tools: Enter service mode',
    description: 'Enter service mode to access your camera software’s internals.',
  },
  '/dev-tools/state-captures/': {
    title: 'Dev Tools: Capture camera modes',
    description: 'Collect camera state across operating modes to help expand Fujimod support.',
  },
  '/dev-tools/map-controls/': {
    title: 'Dev Tools: Map controls',
    description:
      'Record button, dial, and switch changes over USB to help Fujimod identify your camera’s controls.',
  },
  '/bug/': {
    title: 'Report a camera bug · Fujimod',
    description:
      'Retrieve a Fujimod bug report from your camera over USB or from its SD card, then download or submit it.',
  },
  '/releases/latest/': {
    title: 'Latest release · Fujimod',
    description:
      'Fujimod release notes, SD card downloads and installation instructions for your camera.',
  },
  '/recovery/': {
    title: 'Recover your camera · Fujimod',
    description:
      'Tried making your own mod but bricked your camera? Build a recovery SD card from official Fujifilm firmware to restore your device. This usually works and it’s cheaper than buying a new one.',
  },
  '/device/': {
    title: 'Camera sign-in · Fujimod',
    description: 'Approve a Fujimod camera connection with the code shown on the camera.',
  },
};

export function pageMetadata(path: string) {
  const textRoute = textPagePath(path);
  if (textRoute) {
    const page = textPages[textRoute];
    return {
      title: `${page.heading} · Fujimod`,
      description: page.description,
      canonical: siteOrigin + textRoute,
    };
  }
  const normalized = path.endsWith('/') ? path : path + '/';
  const tag = releasePageTag(path);
  if (tag && tag !== 'latest')
    return {
      title: 'Fujimod ' + tag + ' · Release notes',
      description: 'Release notes for Fujimod ' + tag + '.',
      canonical: siteOrigin + releasePath(tag),
    };
  const body = bodyAt(normalized);
  if (body)
    return {
      title: body.model + ' · Fujimod',
      description:
        'Fujimod support, controls and development progress for the Fujifilm ' + body.model + '.',
      canonical: siteOrigin + normalized,
    };
  if (manualPageTitle && isManualPath(normalized))
    return {
      title: `${manualPageTitle(normalized)} · Fujimod`,
      description: 'The Fujimod camera manual.',
      canonical: siteOrigin + normalized,
    };
  const component = focalComponents.find((entry) => componentHref(entry) === normalized);
  if (component)
    return {
      title: `${component.title} · ${isFluidKit(component) ? 'Fluid Kit' : 'FocalUI SDK'} · Fujimod`,
      description:
        component.summary.replace(/\s+/g, ' ').slice(0, 160) || 'FocalUI component reference.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/')
    return {
      title: 'SDK · Fujimod',
      description: 'Developer documentation for FocalUI and Fluid Kit.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/design/')
    return {
      title: 'Design · FujiMod',
      description: 'Interactive camera and companion app prototypes.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/design/custom-settings-layers/')
    return {
      title: 'Custom settings layers · Design · FujiMod',
      description: 'Try layered recipes and bind camera controls to custom settings.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/design/custom-settings-editor/')
    return {
      title: 'Custom settings editor · Design · FujiMod',
      description: 'The custom settings editor and film editor prototype.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/features/custom-settings-editor/')
    return {
      title: 'Custom Settings Editor · FujiMod',
      description: 'The on-camera film editor, running live.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/features/playback/')
    return {
      title: 'Fujimod Playback Demo',
      description:
        'An interactive prototype of a modernized playback UI for Fujifilm cameras with grouped bursts, culling, compare, and calendar views.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/design/app/')
    return {
      title: 'Companion app · Design · FujiMod',
      description:
        'Explore the iPhone companion prototype with sample cameras, photos and custom settings.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/design/kit/')
    return {
      title: 'Design kit · Design · FujiMod',
      description: 'Each term a screen declares, drawn by each theme.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === fluidKitPlayground)
    return {
      title: 'Playground · Fluid Kit · Fujimod',
      description: 'Interactive examples for Fluid Kit’s Glass, gestures, layout, and motion.',
      canonical: siteOrigin + normalized,
    };
  const fluidKitPage = fluidKitPageAt(normalized);
  if (fluidKitPage || normalized === fluidKitRoot)
    return {
      title: fluidKitPage ? `${fluidKitPage.title} · Fluid Kit · Fujimod` : 'Fluid Kit · Fujimod',
      description: 'Interactive examples and API references for the FocalUI port of Fluid Kit.',
      canonical: siteOrigin + normalized,
    };
  if (normalized === '/docs/sdk/focal/')
    return {
      title: 'FocalUI SDK · Fujimod',
      description: 'The FocalUI camera interface toolkit component reference.',
      canonical: siteOrigin + normalized,
    };
  const route = Object.hasOwn(pages, normalized) ? (normalized as keyof typeof pages) : '/';
  return { ...pages[route], canonical: siteOrigin + route };
}
