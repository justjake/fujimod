/* SINGLE: one photo, in the three DISP states: the HUD over the picture,
 * the picture alone, and the information pages. */
import { Match, Show, Switch } from 'solid-js';

import { PictureView } from '../../../design/kit/picture';
import { PlacesTabs } from '../../../design/kit/places';
import {
  Counter,
  FactGrid,
  GroupGlyph,
  LegendChips,
  LockGlyph,
  PhotoMark,
  Stars,
  TitleBar,
} from '../../../design/kit/pieces';
import type { Fact, Picture } from '../../../design/kit/terms';
import { Canvas, Html } from './parts';

/** The histogram laid over the picture. */
export interface SingleHist {
  channels: boolean;
  /** Its edge: from the top, or from the bottom. */
  edge: { top: number } | { bottom: number };
  title: string;
  /** The histogram's drawing, as the engine draws it. */
  body: string;
}

/** The frames of an open group, under the picture. */
export interface SingleStrip {
  /** The captions above the frames, when the HUD is shown. */
  head: { left: string; right: string } | null;
  /** The frames, as the engine draws them. */
  roll: string;
}

export interface SingleMovieBar {
  time: string;
  dur: string;
  pct: number;
  cue: string;
  vol: number;
}

/** What a frame is to the owner, as every DISP state shows it. */
export interface SingleMarks {
  /** The group's badge: its name, with the frame or the count. */
  stack: string | null;
  rating: number;
  protect: boolean;
  mark: 'pick' | 'reject' | null;
  /** The mark was just set. */
  markPop: boolean;
}

export interface SingleHud extends SingleMarks {
  /** The bottom shade is taller for a group's frames. */
  tall: boolean;
  movie: SingleMovieBar | null;
  no: string;
  /** The version the frame is. */
  version: string | null;
  /** The group is closed and ▲ opens it. */
  open: boolean;
  /** DEV or MOV, when nothing else says what the frame is. */
  tag: string | null;
  date: string;
  /** The Custom slot letter, where the look names it. */
  slot: string | null;
  quality: string;
  /** Exposure and recipe; absent for a movie. */
  exposure: { ss: string; f: string; iso: string; ev: string; recipe: string } | null;
}

export interface SinglePhotoBody {
  kind: 'photo';
  scene: string;
  rejected: boolean;
  /** DISP 1: the picture alone. */
  clean: boolean;
  /** The play or pause button over a movie, as the engine draws its icon. */
  button: { icon: string; alpha: number } | null;
  hist: SingleHist | null;
  strip: SingleStrip | null;
  hud: SingleHud | null;
}

export interface SingleInfoBody extends SingleMarks {
  kind: 'info';
  no: string;
  date: string;
  roll: string | null;
  scene: string;
  thumb: { w: number; h: number };
  hiClip: boolean;
  af: { x: number; y: number; size: number } | null;
  col: { x: number; w: number; gap: number; size: number };
  hist: string;
  ss: string;
  f: string;
  iso: string;
  ev: string;
  lens: string;
  fl: string;
  mode: string;
  quality: string;
  drive: string;
  /** Top of the page section. */
  secTop: number;
  tabs: readonly string[];
  page: number;
  recipe: string | null;
  slotTag: string | null;
  rows: readonly { k: string; v: string; dim: boolean }[];
}

export interface SingleModel {
  view: 'single';
  body: { kind: 'none' } | SinglePhotoBody | SingleInfoBody;
}

function Hist(props: { h: SingleHist }) {
  return (
    <div
      class={`abs hist-ov${props.h.channels ? ' is-channels' : ''}`}
      style={{
        right: '20px',
        ...('top' in props.h.edge
          ? { top: `${props.h.edge.top}px` }
          : { bottom: `${props.h.edge.bottom}px` }),
      }}
    >
      <div class="hist-ov-head">
        <span>{props.h.title}</span>
        <span>▼ HIDE</span>
      </div>
      <Html html={props.h.body} />
    </div>
  );
}

function Strip(props: { s: SingleStrip }) {
  return (
    <>
      <Show when={props.s.head}>
        {(h) => (
          <div
            class="abs strip"
            style={{
              left: '20px',
              top: '314px',
              width: '680px',
              display: 'flex',
              'justify-content': 'space-between',
              'align-items': 'center',
              'font-size': '16.5px',
              'letter-spacing': '.4px',
            }}
          >
            <span class="stripcap">{h().left}</span>
            <span class="stripcap">{h().right}</span>
          </div>
        )}
      </Show>
      <Html html={props.s.roll} />
    </>
  );
}

function MovieBar(props: { m: SingleMovieBar }) {
  return (
    <div
      class="abs k-over pb-movie"
      style={{
        left: '20px',
        top: '416px',
        width: '680px',
        display: 'flex',
        'align-items': 'center',
        gap: '14px',
        'font-size': '20px',
      }}
    >
      <span>{props.m.time}</span>
      <div class="pb-movie-track">
        <div class="pb-movie-fill" style={{ width: `${props.m.pct}%` }} />
        <div class="pb-movie-thumb k-round" style={{ left: `calc(${props.m.pct}% - 8px)` }} />
      </div>
      <span>{props.m.dur}</span>
      <span style={{ 'font-size': '15.5px', 'letter-spacing': '.5px' }}>{props.m.cue}</span>
      <span style={{ 'font-size': '17px' }}>{`VOL ${props.m.vol}`}</span>
    </div>
  );
}

/** What the HUD says about the frame, as the kit's Picture term. */
function pictureOf(h: SingleHud): Picture {
  return {
    title: h.version ? `${h.no} · ${h.version}` : h.no,
    when: h.date,
    belongs: h.stack
      ? { text: h.stack, group: true }
      : h.tag
        ? { text: h.tag, group: false }
        : undefined,
    rating: h.rating || undefined,
    protected: h.protect,
    mark: h.mark,
    markPop: h.markPop,
    file: h.quality,
    exposure: h.exposure ? [h.exposure.ss, h.exposure.f, h.exposure.iso, h.exposure.ev] : undefined,
    look: h.exposure
      ? { recipe: h.exposure.recipe, slot: h.slot ?? undefined, size: '3:2 L' }
      : undefined,
  };
}

function PhotoBody(props: { b: SinglePhotoBody }) {
  const b = () => props.b;
  return (
    <>
      <div class="photo">
        <Html html={b().scene} />
      </div>
      <Show when={b().rejected}>
        <div class="abs" style={{ inset: 0, background: 'rgba(0,0,0,.35)' }} />
      </Show>
      <Show when={b().button}>
        {(btn) => (
          <div
            class="abs mbtn k-round"
            style={{
              left: '315px',
              top: '195px',
              width: '90px',
              height: '90px',
              'border-radius': '50%',
              background: `rgba(0,0,0,${btn().alpha})`,
              display: 'flex',
              'align-items': 'center',
              'justify-content': 'center',
            }}
          >
            <Html html={btn().icon} />
          </div>
        )}
      </Show>
      <Show
        when={b().hud}
        fallback={
          <>
            <Show when={b().hist}>{(h) => <Hist h={h()} />}</Show>
            <Show when={b().strip}>{(s) => <Strip s={s()} />}</Show>
          </>
        }
      >
        {(hud) => (
          <>
            <div class="pb-hud" data-tall={hud().tall ? '' : undefined}>
              <PictureView picture={pictureOf(hud())} />
              <Show when={hud().open}>
                <LegendChips legend={[{ cap: 'up', label: 'OPEN' }]} corner="top-left" inset={64} />
              </Show>
            </div>
            <Show when={hud().movie}>{(m) => <MovieBar m={m()} />}</Show>
            <Show when={b().strip}>{(s) => <Strip s={s()} />}</Show>
            <Show when={b().hist}>{(h) => <Hist h={h()} />}</Show>
          </>
        )}
      </Show>
    </>
  );
}

function InfoBody(props: { b: SingleInfoBody }) {
  const b = () => props.b;
  const places = () => ({
    places: b().tabs.map((name) => ({ name })),
    index: b().page,
    set: () => {},
  });
  const facts = (): Fact[] =>
    b().rows.map((r) => ({ term: 'fact', label: r.k, value: r.v, dim: r.dim }));
  const column = (): Fact[] => [
    { term: 'fact', label: 'LENS', value: `${b().lens} · ${b().fl}` },
    { term: 'fact', label: 'MODE', value: b().mode },
    { term: 'fact', label: 'FILE', value: `3:2 L · ${b().quality} · ${b().drive}` },
  ];
  return (
    <>
      <Canvas />
      <div class="abs" style={{ left: 0, top: 0, width: '720px' }}>
        <TitleBar
          title={b().no}
          after={
            <Show when={b().stack}>
              {(stack) => (
                <span class="k-badge" data-part="belongs">
                  <GroupGlyph size={16} />
                  {stack()}
                </span>
              )}
            </Show>
          }
        >
          <Show when={b().rating}>
            <span class="pb-info-stars">
              <Stars count={b().rating} max={5} />
            </span>
          </Show>
          <Show when={b().protect}>
            <span class="pb-info-stars">
              <LockGlyph />
            </span>
          </Show>
          <PhotoMark mark={b().mark} pop={b().markPop} />
          <span>{b().date}</span>
        </TitleBar>
      </div>
      <Show when={b().roll}>{(r) => <Html html={r()} />}</Show>
      <div
        class="abs info-thumb"
        style={{
          left: '20px',
          top: '58px',
          width: `${b().thumb.w}px`,
          height: `${b().thumb.h}px`,
          overflow: 'hidden',
        }}
      >
        <Html html={b().scene} />
        <Show when={b().hiClip}>
          <div class="blink" />
          <div
            class="badge"
            style={{
              position: 'absolute',
              left: '6px',
              top: '6px',
              background: 'rgba(195,28,36,.88)',
              'font-size': '13px',
            }}
          >
            HI CLIP
          </div>
        </Show>
        <Show when={b().af}>
          {(a) => (
            <div
              class="abs"
              style={{
                left: `${a().x}px`,
                top: `${a().y}px`,
                width: `${a().size}px`,
                height: `${a().size}px`,
                border: '2px solid #4cd964',
                'box-shadow': '0 0 0 1px rgba(0,0,0,.6)',
              }}
            />
          )}
        </Show>
      </div>
      <div
        class="abs"
        style={{
          left: `${b().col.x}px`,
          top: '58px',
          width: `${b().col.w}px`,
          display: 'flex',
          'flex-direction': 'column',
          gap: `${b().col.gap}px`,
        }}
      >
        <Html html={b().hist} />
        <div class="pb-info-exposure" style={{ 'font-size': `${b().col.size}px` }}>
          <span>{b().ss}</span>
          <span>{b().f}</span>
          <span>{b().iso}</span>
          <span>{b().ev}</span>
        </div>
        <FactGrid facts={column()} class="pb-info-column" />
      </div>
      <div class="abs pb-info-sec" style={{ left: 0, top: `${b().secTop}px`, width: '720px' }}>
        <PlacesTabs
          places={places()}
          note={
            <>
              <Show when={b().recipe !== null}>
                <span class="pb-info-recipe">{b().recipe}</span>
                <Show when={b().slotTag}>{(t) => <span class="k-badge">{`IN ${t()}`}</span>}</Show>
              </Show>
              <Counter at={b().page + 1} of={3} />
            </>
          }
        />
        <FactGrid facts={facts()} columns={3} class="info-grid" />
      </div>
    </>
  );
}

export function SingleView(props: { model: SingleModel }) {
  return (
    <Switch>
      <Match when={props.model.body.kind === 'none'}>
        <div
          class="abs"
          style={{
            inset: 0,
            display: 'flex',
            'align-items': 'center',
            'justify-content': 'center',
            'font-size': '26px',
            color: '#ccc',
            background: '#111',
          }}
        >
          NO IMAGE
        </div>
      </Match>
      <Match when={props.model.body.kind === 'photo' && (props.model.body as SinglePhotoBody)}>
        {(b) => <PhotoBody b={b()} />}
      </Match>
      <Match when={props.model.body.kind === 'info' && (props.model.body as SingleInfoBody)}>
        {(b) => <InfoBody b={b()} />}
      </Match>
    </Switch>
  );
}
