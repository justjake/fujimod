import { focalComponents } from './sdk-data';
import { componentHref, focalRoot, fluidKitRoot, isFluidKit } from './sdk-routes';
import { fluidKitPagePath, fluidKitPages, fluidKitPlayground } from './fluid-kit-pages';

const primitives = new Set([
  'artwork',
  'caret',
  'changed-dot',
  'checkbox',
  'checkmark',
  'custom',
  'drop-shadow',
  'floating-chevron',
  'focus-bar',
  'grid',
  'image',
  'inline-text',
  'material',
  'monogram',
  'pointer',
  'row-card',
  'scroll-arrow',
  'switch',
  'theme-assets',
  'value',
  'vector-icon',
]);
const reference = new Set(['action-kind', 'components']);
export const coreComponents = focalComponents.filter((component) => !isFluidKit(component));
export const focalGroups = [
  {
    id: 'primitives',
    title: 'Primitives',
    example: 'material',
    description: 'Drawing and layout building blocks for your own controls.',
    components: coreComponents.filter((component) => primitives.has(component.slug)),
  },
  {
    id: 'compositions',
    title: 'Compositions',
    example: 'fly-out-picker',
    description: 'Controls and screens that combine layout, drawing, focus, and input.',
    components: coreComponents.filter(
      (component) => !primitives.has(component.slug) && !reference.has(component.slug),
    ),
  },
  {
    id: 'shared-api',
    title: 'Shared API',
    components: coreComponents.filter((component) => reference.has(component.slug)),
  },
].filter((group) => group.components.length);

const focalChapters = focalGroups.map((group) => ({
  title: group.title,
  pages: group.components.map((component) => ({
    title: component.title,
    href: componentHref(component),
  })),
}));

export const libraryReferences = focalComponents.filter(isFluidKit);
export const apiLinks = libraryReferences.map((entry) => ({
  title: entry.title,
  href: componentHref(entry),
}));
export const playgroundLink = { title: 'Playground', href: fluidKitPlayground };
export const componentLinks = fluidKitPages.map((page) => ({
  title: page.title,
  href: fluidKitPagePath(page.slug),
}));
const fluidKitChapters = [
  { title: 'Examples', pages: [playgroundLink] },
  { title: 'Guides', pages: componentLinks },
  ...(apiLinks.length ? [{ title: 'C API', pages: apiLinks }] : []),
];

export const sdkDirectory = [
  {
    title: 'FocalUI',
    href: focalRoot,
    description:
      'Declarative multi-touch UI framework inspired by SwiftUI and rendered on the GPU.',
    chapters: focalChapters,
  },
  {
    title: 'Fluid Kit',
    href: fluidKitRoot,
    description: 'Glass, gesture, and motion components built on FocalUI.',
    chapters: fluidKitChapters,
  },
];
