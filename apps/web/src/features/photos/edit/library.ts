/* What the SD card holds about edits, shared by playback and the editor: each
   shot's edit with its undo history, its saved versions and its cover.

   A shot's versions are its JPEGs: AS SHOT when the camera wrote one, each
   saved version, and the unsaved version while the edit differs from the
   last one saved. The camera's JPEG is never replaced; the unsaved version
   is the only file an edit rewrites. */
import { createSignal } from 'solid-js';

import { CARD_RECIPES } from '../../../docs/design/custom-settings-editor/model';
import type { Photo } from '../playback/types';
import { asShot, sameEdit, type Edit } from './edit';

/** A custom settings slot on the SD card: a name and the look it holds. */
export interface Slot {
  name: string;
  film: string;
  recipe: Edit['recipe'];
}

export const SLOT_NAMES = ['C1', 'C2', 'C3', 'C4', 'C5', 'C6', 'C7'] as const;
export type SlotName = (typeof SLOT_NAMES)[number];

export type VersionKind = 'as-shot' | 'saved' | 'unsaved';

export interface Version {
  kind: VersionKind;
  /** V1, V2, ... in the order they were made; AS SHOT is 0. */
  number: number;
  edit: Edit;
  /** When it was saved or last changed, for RECENT EDITS. */
  at: number;
}

interface Development {
  history: Edit[];
  /** The history's current entry. */
  at: number;
  saved: { number: number; edit: Edit; at: number }[];
  /** How many version numbers have been given; erasing one never reuses
   * its number. */
  made: number;
  /** The version the library shows, by number; the newest saved when
   * unset. */
  cover?: number;
  /** When the edit last changed. */
  changed: number;
}

export interface Library {
  /** The shot's current edit. */
  edit: (photo: Photo) => Edit;
  /** Changes the edit; the change can be undone. */
  change: (photo: Photo, edit: Edit) => void;
  undo: (photo: Photo) => boolean;
  redo: (photo: Photo) => boolean;
  canUndo: (photo: Photo) => boolean;
  canRedo: (photo: Photo) => boolean;
  /** The edit differs from the last version saved, or from AS SHOT. */
  unsaved: (photo: Photo) => boolean;
  /** What the edit is compared with: the last version saved, or AS SHOT. */
  baseline: (photo: Photo) => Edit;
  slots: () => Readonly<Partial<Record<SlotName, Slot>>>;
  setSlot: (name: SlotName, slot: Slot) => void;
  /** Keeps the unsaved version as a saved one; its number. */
  save: (photo: Photo) => number | null;
  versions: (photo: Photo) => Version[];
  /** The version the library shows for the shot. */
  cover: (photo: Photo) => Version;
  setCover: (photo: Photo, number: number) => void;
  /** Erases a saved version. */
  erase: (photo: Photo, number: number) => void;
  /** Every saved version, newest first. */
  recent: (photos: readonly Photo[]) => { photo: Photo; version: Version }[];
  /** Changes whenever any shot's edit or versions change. */
  revision: () => unknown;
}

export function createLibrary(): Library {
  const [store, setStore] = createSignal<ReadonlyMap<number, Development>>(new Map());
  const [slots, setSlots] = createSignal<Partial<Record<SlotName, Slot>>>(
    Object.fromEntries(
      CARD_RECIPES.map((r) => [r.slot, { name: r.name, film: r.filmId, recipe: r.recipe }]),
    ),
  );
  let clock = 0;
  const now = () => ++clock;
  const dev = (photo: Photo): Development =>
    store().get(photo.no) ?? { history: [asShot(photo)], at: 0, saved: [], made: 0, changed: 0 };
  const put = (photo: Photo, next: Development) => setStore((s) => new Map(s).set(photo.no, next));

  const edit = (photo: Photo) => {
    const d = dev(photo);
    return d.history[d.at];
  };
  const baseline = (photo: Photo) => {
    const d = dev(photo);
    return d.saved.length ? d.saved[d.saved.length - 1].edit : asShot(photo);
  };
  const unsaved = (photo: Photo) => !sameEdit(edit(photo), baseline(photo));
  const versions = (photo: Photo): Version[] => {
    const d = dev(photo);
    const list: Version[] = [];
    if (photo.jpeg) list.push({ kind: 'as-shot', number: 0, edit: asShot(photo), at: 0 });
    for (const s of d.saved) list.push({ kind: 'saved', ...s });
    if (unsaved(photo))
      list.push({
        kind: 'unsaved',
        number: d.made + 1,
        edit: edit(photo),
        at: d.changed,
      });
    return list;
  };

  return {
    edit,
    change: (photo, next) => {
      const d = dev(photo);
      if (sameEdit(next, d.history[d.at])) return;
      put(photo, {
        ...d,
        history: [...d.history.slice(0, d.at + 1), next],
        at: d.at + 1,
        changed: now(),
      });
    },
    undo: (photo) => {
      const d = dev(photo);
      if (d.at === 0) return false;
      put(photo, { ...d, at: d.at - 1, changed: now() });
      return true;
    },
    redo: (photo) => {
      const d = dev(photo);
      if (d.at >= d.history.length - 1) return false;
      put(photo, { ...d, at: d.at + 1, changed: now() });
      return true;
    },
    canUndo: (photo) => dev(photo).at > 0,
    canRedo: (photo) => {
      const d = dev(photo);
      return d.at < d.history.length - 1;
    },
    unsaved,
    baseline,
    slots,
    setSlot: (name, slot) => setSlots((s) => ({ ...s, [name]: slot })),
    save: (photo) => {
      if (!unsaved(photo)) return null;
      const d = dev(photo);
      const number = d.made + 1;
      put(photo, {
        ...d,
        saved: [...d.saved, { number, edit: edit(photo), at: now() }],
        made: number,
        cover: undefined,
      });
      return number;
    },
    versions,
    cover: (photo) => {
      const list = versions(photo).filter((v) => v.kind !== 'unsaved');
      const chosen = dev(photo).cover;
      return (
        list.find((v) => v.number === chosen) ??
        list[list.length - 1] ??
        versions(photo)[0] ?? { kind: 'as-shot', number: 0, edit: asShot(photo), at: 0 }
      );
    },
    setCover: (photo, number) => put(photo, { ...dev(photo), cover: number }),
    erase: (photo, number) => {
      const d = dev(photo);
      put(photo, {
        ...d,
        saved: d.saved.filter((s) => s.number !== number),
        cover: d.cover === number ? undefined : d.cover,
      });
    },
    recent: (photos) =>
      photos
        .flatMap((photo) =>
          versions(photo)
            .filter((v) => v.kind === 'saved')
            .map((version) => ({ photo, version })),
        )
        .sort((a, b) => b.version.at - a.version.at),
    revision: store,
  };
}
