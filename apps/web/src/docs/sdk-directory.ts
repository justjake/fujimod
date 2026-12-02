import type { DocsSection } from './DocsLayout';

export type SdkLibrary = Required<DocsSection> & { description: string };
declare const __FUJIMOD_SDK_DIRECTORY__: readonly SdkLibrary[];
export const sdkDirectory = __FUJIMOD_SDK_DIRECTORY__;
export const sdkHome = { title: 'SDK', href: '/docs/' };
