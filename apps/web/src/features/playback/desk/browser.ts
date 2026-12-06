/* A window's library browser: the place it shows, the sorting, the chosen
   frames and the bar's open menu, and what its taps and actions do. The
   phone's Collection and the tablet and desktop frame arrange the same
   browser differently. */
import { createMemo, createSignal } from 'solid-js';

import type { Photo } from '../types';
import {
  chosenFrames,
  chosenLabel,
  collection,
  erase,
  folders,
  nextFolder,
  select,
  type Library,
  type Place,
  type SortOrder,
  type Tile,
} from './library';

/** The bar's menu that is open, or the erase question. */
export type BarMenu = 'rate' | 'move' | 'erase' | null;

export interface BrowserOptions {
  lib: Library;
  /** Changes whenever the library does. */
  tick: () => number;
  /** The frame on show. */
  focused: () => Photo | null;
  show: (p: Photo) => void;
  /** After an action changed frames. */
  changed: () => void;
  toast: (text: string) => void;
  order: SortOrder;
  /** The bar acts on one chosen frame too, where nothing else shows its
   * actions. */
  barForOne?: boolean;
}

export function createBrowser(o: BrowserOptions) {
  const [place, setPlace] = createSignal<Place>({ kind: 'all' });
  const [order, setOrder] = createSignal<SortOrder>(o.order);
  const [flat, setFlat] = createSignal(false);
  const [chosen, setChosen] = createSignal<ReadonlySet<string>>(new Set());
  const [anchor, setAnchor] = createSignal<string | null>(null);
  const [selecting, setSelecting] = createSignal(false);
  const [menu, setMenu] = createSignal<BarMenu>(null);
  const [made, setMade] = createSignal<number[]>([]);

  const bands = createMemo(() => {
    o.tick();
    return collection(o.lib, place(), order(), flat());
  });
  const tiles = createMemo(() => bands().flatMap((b) => b.tiles));
  const frames = createMemo(() => {
    o.tick();
    return chosenFrames(tiles(), chosen());
  });
  const folderList = createMemo(() => {
    o.tick();
    return folders(o.lib, made());
  });
  /** The bar shows while frames are chosen, or SELECT is on. */
  const barShown = () => selecting() || frames().length > (o.barForOne ? 0 : 1);
  /** What the bar and the keys act on: the chosen frames, or the one on show. */
  const acting = (): Photo[] => {
    if (barShown() && frames().length) return frames();
    const f = o.focused();
    return f ? [f] : [];
  };
  const isFocused = (t: Tile) => {
    const f = o.focused();
    return f !== null && (t.photo === f || t.frames.includes(f));
  };

  const goTo = (p: Place) => {
    setPlace(p);
    setChosen(new Set<string>());
    setAnchor(null);
    setMenu(null);
  };
  const newFolder = () => {
    const f = nextFolder(o.lib, made());
    setMade([...made(), f]);
    return f;
  };
  /** A click: one frame; Shift a range; Command, Ctrl or SELECT one more. */
  const tap = (t: Tile, event: MouseEvent) => {
    const how =
      selecting() || event.metaKey || event.ctrlKey ? 'toggle' : event.shiftKey ? 'range' : 'one';
    setChosen(select(tiles(), chosen(), anchor(), t.key, how));
    if (how !== 'range') setAnchor(t.key);
    setMenu(null);
    if (how === 'one') o.show(t.photo);
  };
  /** Moves the focus `by` tiles, choosing that one. */
  const step = (by: number) => {
    const list = tiles();
    const at = list.findIndex(isFocused);
    const next = list[Math.max(0, Math.min(list.length - 1, at + by))];
    if (!next) return;
    setChosen(new Set([next.key]));
    setAnchor(next.key);
    o.show(next.photo);
  };
  const act = (fn: (frames: Photo[]) => void, on = acting()) => {
    fn(on);
    setMenu(null);
    o.changed();
  };
  const eraseActing = () => {
    const { erased, kept } = erase(acting());
    setChosen(new Set<string>());
    setMenu(null);
    o.changed();
    o.toast(kept ? `ERASED ${erased} · ${kept} PROTECTED KEPT` : `ERASED ${chosenLabel(erased)}`);
  };

  return {
    lib: o.lib,
    tick: o.tick,
    place,
    goTo,
    order,
    setOrder,
    flat,
    setFlat,
    selecting,
    setSelecting,
    menu,
    setMenu,
    bands,
    tiles,
    frames,
    folders: folderList,
    barShown,
    acting,
    isFocused,
    chosen: (t: Tile) => barShown() && chosen().has(t.key),
    newFolder,
    tap,
    step,
    act,
    eraseActing,
  };
}

export type Browser = ReturnType<typeof createBrowser>;
