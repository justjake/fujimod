/* The Collection pane of an upright window: the places as tabs, the sorting
   and SELECT under them, the bar that acts on the chosen frames, then the
   thumbnails under their sessions, or the month under CALENDAR. Choosing a
   frame shows it in the picture above; choosing a day shows its frames. */
import { Show, createMemo, createSignal } from 'solid-js';

import { PlacesTabs } from '../../../design/kit/places';
import { Scope } from '../../../design/kit/pieces';
import type { ScreenSize } from '../../../design/kit/screen';
import { SAMPLE_MONTH } from '../sample-card';
import type { Photo } from '../types';
import { MonthGrid, monthCells } from '../views/month';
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

/** A tab: a place, or the month to choose a day from. */
type Tab = Place | { kind: 'calendar' };

export function Collection(props: CollectionProps) {
  const b = createBrowser({ ...props, order: 'newest', barForOne: true });
  const [calendar, setCalendar] = createSignal(false);
  const tabs = createMemo((): Tab[] => [
    { kind: 'all' },
    { kind: 'picks' },
    { kind: 'recent' },
    { kind: 'calendar' },
    { kind: 'rejects' },
    ...b.folders().map((f): Place => ({ kind: 'folder', folder: f.folder })),
  ]);
  const cells = createMemo(() => {
    props.tick();
    const p = b.place();
    return monthCells(props.lib.live(), p.kind === 'day' ? p.day : null);
  });
  const days = () => cells().filter((c) => c.count).length;
  const current = () =>
    tabs().findIndex((t) =>
      t.kind === 'calendar'
        ? calendar() || b.place().kind === 'day'
        : !calendar() && samePlace(t, b.place()),
    );
  const choose = (t: Tab | undefined) => {
    if (!t) return b.goTo({ kind: 'folder', folder: b.newFolder() });
    setCalendar(t.kind === 'calendar');
    if (t.kind !== 'calendar') b.goTo(t);
  };
  const openDay = (day: number) => {
    if (!cells().some((c) => c.inMonth && c.date === day && c.count)) return;
    setCalendar(false);
    b.goTo({ kind: 'day', day });
  };
  const room = () => props.size.w - 2 * PAD;
  const cols = () => Math.max(2, Math.ceil((room() + GAP) / (TILE_MAX + GAP)));
  const dayH = () => Math.round(((room() - 6 * GAP) / 7) * 0.8);

  return (
    <div class="dk-col" style={{ width: `${props.size.w}px`, height: `${props.size.h}px` }}>
      <div class="dk-places">
        <PlacesTabs
          places={{
            places: [
              ...tabs().map((t) =>
                t.kind === 'calendar'
                  ? { name: 'CALENDAR', count: days() }
                  : { name: placeLabel(t), count: (b.tick(), placeCount(props.lib, t)) },
              ),
              { name: '+ NEW FOLDER' },
            ],
            index: current(),
            set: (i) => choose(tabs()[i]),
          }}
        />
      </div>

      <Show
        when={!calendar()}
        fallback={
          <div class="dk-grid dk-col-cal">
            <div class="dk-months">
              <span class="dk-year">
                {SAMPLE_MONTH.name} {SAMPLE_MONTH.year}
              </span>
            </div>
            <MonthGrid cells={cells()} cellH={dayH()} tap={openDay} />
          </div>
        }
      >
        <Show when={b.place().kind === 'day'}>
          <div class="dk-day-head">
            <button type="button" class="k-chip" onClick={() => setCalendar(true)}>
              ‹ {SAMPLE_MONTH.name}
            </button>
          </div>
        </Show>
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
      </Show>

      <EraseQuestion browser={b} />
    </div>
  );
}
