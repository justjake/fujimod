/* The Collection pane of an upright window: the places as tabs, the sorting
   and SELECT under them, the bar that acts on the chosen frames, then the
   thumbnails under their sessions. Choosing a frame shows it in the picture
   above. */
import { createMemo } from 'solid-js';

import { PlacesTabs } from '../../../design/kit/places';
import { Scope } from '../../../design/kit/pieces';
import type { ScreenSize } from '../../../design/kit/screen';
import type { Photo } from '../types';
import { createBrowser } from './browser';
import { EraseQuestion, SelectionBar, ThumbGrid } from './browse';
import {
  SORT_ORDERS,
  placeCount,
  placeLabel,
  samePlace,
  type Library,
  type Place,
} from './library';

/** A thumbnail's width at most, in screen pixels: the columns follow. */
const TILE_MAX = 118;
const GAP = 4;
const PAD = 10;

export interface CollectionProps {
  lib: Library;
  /** Changes whenever the library does. */
  tick: () => number;
  /** The frame in the picture. */
  focused: () => Photo | null;
  size: ScreenSize;
  show: (p: Photo) => void;
  edit: (p: Photo) => void;
  /** After the bar changed frames. */
  changed: () => void;
  toast: (text: string) => void;
}

export function Collection(props: CollectionProps) {
  const b = createBrowser({ ...props, order: 'newest', barForOne: true });
  const places = createMemo((): Place[] => [
    { kind: 'all' },
    { kind: 'picks' },
    { kind: 'recent' },
    ...b.folders().map((f): Place => ({ kind: 'folder', folder: f.folder })),
  ]);
  const room = () => props.size.w - 2 * PAD;
  const cols = () => Math.max(2, Math.ceil((room() + GAP) / (TILE_MAX + GAP)));

  return (
    <div class="dk-col" style={{ width: `${props.size.w}px`, height: `${props.size.h}px` }}>
      <div class="dk-places">
        <PlacesTabs
          places={{
            places: [
              ...places().map((p) => ({
                name: placeLabel(p),
                count: (b.tick(), placeCount(props.lib, p)),
              })),
              { name: '+ NEW FOLDER' },
            ],
            index: places().findIndex((p) => samePlace(p, b.place())),
            set: (i) => b.goTo(places()[i] ?? { kind: 'folder', folder: b.newFolder() }),
          }}
        />
      </div>

      <div class="dk-sort">
        <Scope
          names={SORT_ORDERS.map((o) => o.label)}
          index={SORT_ORDERS.findIndex((o) => o.v === b.order())}
          tap={(i) => b.place().kind !== 'recent' && b.setOrder(SORT_ORDERS[i].v)}
        />
        <Scope
          names={['SELECT']}
          index={b.selecting() ? 0 : -1}
          tap={() => b.setSelecting(!b.selecting())}
        />
      </div>

      <SelectionBar browser={b} edit={props.edit} />

      <div class="dk-grid">
        <ThumbGrid browser={b} width={room()} cols={cols()} gap={GAP} />
      </div>

      <EraseQuestion browser={b} />
    </div>
  );
}
