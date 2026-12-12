import type { FocalComponent } from './sdk-data';

export const cameraIconsRoot = '/docs/sdk/icons/';
export const focalRoot = '/docs/sdk/focal/';
export const fluidKitRoot = '/docs/fluid-kit/';

export const isFluidKit = (component: FocalComponent) =>
  component.header.startsWith('focal/fluid-kit/');

export const componentHref = (component: FocalComponent) =>
  (isFluidKit(component) ? fluidKitRoot + 'api/' : focalRoot + 'components/') +
  component.slug +
  '/';
