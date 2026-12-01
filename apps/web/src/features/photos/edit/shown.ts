/* The library's versions as playback shows them: their names and developed
   pictures, and which one is the cover. */
import { createSignal } from 'solid-js';

import type { ShotVersions } from '../playback/types';
import type { Library, Version } from './library';
import { onVersionImage, versionImage } from './render';

export const versionName = (v: Version) => (v.kind === 'as-shot' ? 'AS SHOT' : `V${v.number}`);

export interface ShownVersions {
  versions: ShotVersions;
  /** Changes when a version changes or its picture is ready. */
  revision: () => unknown;
}

export function shownVersions(library: Library): ShownVersions {
  const [images, setImages] = createSignal(0);
  onVersionImage(() => setImages((n) => n + 1));
  return {
    versions: {
      list: (photo) =>
        library.versions(photo).map((v) => ({
          name: versionName(v),
          image: v.kind === 'as-shot' ? undefined : versionImage(photo, v.edit),
        })),
      cover: (photo) => {
        const cover = library.cover(photo);
        return Math.max(
          0,
          library.versions(photo).findIndex((v) => v.number === cover.number),
        );
      },
      recent: (photos) =>
        library.recent(photos).map(({ photo, version }) => ({
          photo,
          index: library.versions(photo).findIndex((v) => v.number === version.number),
        })),
      saved: (photo) => library.versions(photo).filter((v) => v.kind === 'saved').length,
      erase: (photo) => {
        for (const v of library.versions(photo))
          if (v.kind === 'saved') library.erase(photo, v.number);
      },
    },
    revision: () => [library.revision(), images()],
  };
}
