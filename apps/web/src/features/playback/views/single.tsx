/* SINGLE: one photo, in the three DISP states: the HUD over the picture,
 * the picture alone, and the information pages. */
import { For, Match, Show, Switch } from 'solid-js';

import { ICONS } from '../icons';
import { Canvas, Html, Title } from './parts';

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

/** What the badge beside the frame number says. */
export interface SingleChip {
  /** A group's badge: its name, with the frame or the count. */
  stack: string | null;
  /** The version the frame is, in green. */
  version: string | null;
  open: boolean;
  /** DEV or MOV, when nothing else says what the frame is. */
  tag: string | null;
}

export interface SingleHud {
  /** The bottom scrim is taller for a group's frames. */
  tall: boolean;
  movie: SingleMovieBar | null;
  neutral: boolean;
  no: string;
  chip: SingleChip;
  date: string;
  /** Markup the engine draws: stars, the lock and the pick or reject mark. */
  stars: string;
  lock: string;
  marks: string;
  /** The Custom slot letter shown in purple. */
  slot: string | null;
  quality: string;
  /** Exposure and recipe; absent for a movie. */
  exposure: {
    ss: string;
    f: string;
    iso: string;
    ev: string;
    recipe: string;
    purple: boolean;
  } | null;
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

export interface SingleInfoBody {
  kind: 'info';
  no: string;
  /** The group badge beside the frame number. */
  stack: string | null;
  lock: string;
  marks: string;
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
  stars: string;
  /** Top of the page section. */
  secTop: number;
  tabs: readonly string[];
  page: number;
  recipe: string | null;
  slotTag: string | null;
  rows: readonly { k: string; v: string; color: string }[];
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
      class="abs ov"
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
      <div
        style={{
          position: 'relative',
          flex: '1',
          height: '6px',
          'border-radius': '3px',
          background: 'rgba(255,255,255,.35)',
        }}
      >
        <div
          style={{
            position: 'absolute',
            left: '0',
            top: '0',
            height: '6px',
            width: `${props.m.pct}%`,
            'border-radius': '3px',
            background: '#fff',
          }}
        />
        <div
          style={{
            position: 'absolute',
            left: `calc(${props.m.pct}% - 8px)`,
            top: '-5px',
            width: '16px',
            height: '16px',
            'border-radius': '50%',
            background: '#fff',
          }}
        />
      </div>
      <span style={{ color: '#eee' }}>{props.m.dur}</span>
      <span
        class="ov-sm"
        style={{ color: '#ddd', 'font-size': '15.5px', 'letter-spacing': '.5px' }}
      >
        {props.m.cue}
      </span>
      <span style={{ color: '#ddd', 'font-size': '17px' }}>{`VOL ${props.m.vol}`}</span>
    </div>
  );
}

function Chip(props: { c: SingleChip }) {
  return (
    <>
      <Show when={props.c.stack}>
        {(s) => (
          <span class="chip" data-t="chip">
            <Html html={ICONS.stack()} />
            <span>{s()}</span>
          </span>
        )}
      </Show>
      <Show when={props.c.version}>
        {(v) => (
          <span
            class="chip"
            style={{
              background: 'rgba(65,199,100,.22)',
              border: '1px solid rgba(65,199,100,.65)',
              color: '#bdf5ca',
            }}
          >
            {v()}
          </span>
        )}
      </Show>
      <Show when={props.c.open}>
        <span
          class="ov-sm"
          style={{ 'font-size': '16.5px', 'font-weight': '500', color: '#f4f4f4' }}
        >
          ▲ OPEN
        </span>
      </Show>
      <Show when={props.c.tag}>{(t) => <span class="chip">{t()}</span>}</Show>
    </>
  );
}

function Hud(props: { h: SingleHud }) {
  const h = () => props.h;
  return (
    <>
      <div
        class="abs ov"
        style={{
          left: '20px',
          top: '14px',
          width: '680px',
          display: 'flex',
          'align-items': 'flex-start',
          'justify-content': 'space-between',
        }}
      >
        <div class="hudpill" style={{ display: 'flex', 'flex-direction': 'column', gap: '3px' }}>
          <div style={{ display: 'flex', 'align-items': 'center', gap: '12px' }}>
            <span style={{ 'font-size': `${h().neutral ? 23 : 26}px`, 'letter-spacing': '1px' }}>
              {h().no}
            </span>
            <Chip c={h().chip} />
          </div>
          <div
            class="ov-sm"
            style={{
              'font-size': '16.5px',
              'font-weight': '500',
              color: '#f2f2f2',
              'letter-spacing': '.35px',
            }}
          >
            {h().date}
          </div>
        </div>
        <div class="hudpill" style={{ display: 'flex', 'align-items': 'center', gap: '11px' }}>
          <Show when={h().stars}>
            <Html html={h().stars} />
          </Show>
          <Show when={h().lock}>
            <Html html={h().lock} />
          </Show>
          <Show when={h().marks}>
            <Html html={h().marks} />
          </Show>
          <Show when={h().slot}>
            {(s) => (
              <span
                style={{
                  padding: '1px 7px',
                  'border-radius': '4px',
                  background: '#8f6ae8',
                  'font-size': '18px',
                  'font-weight': '700',
                }}
              >
                {s()}
              </span>
            )}
          </Show>
          <span
            class="ov-md"
            style={{ 'font-size': '19px', 'font-weight': '500', color: '#f0f0f0' }}
          >
            {h().quality}
          </span>
        </div>
      </div>
    </>
  );
}

function HudBottom(props: { h: SingleHud; e: NonNullable<SingleHud['exposure']> }) {
  const e = () => props.e;
  return (
    <div
      class="abs ov"
      style={{
        left: '20px',
        bottom: '14px',
        width: '680px',
        display: 'flex',
        'justify-content': 'space-between',
        'align-items': 'center',
      }}
    >
      <div
        class="hudpill"
        style={{ display: 'flex', gap: '20px', 'font-size': `${props.h.neutral ? 23 : 25}px` }}
      >
        <span>{e().ss}</span>
        <span>{e().f}</span>
        <span>{e().iso}</span>
        <span>{e().ev}</span>
      </div>
      <Show
        when={props.h.neutral}
        fallback={
          <div
            class="hudpill"
            style={{
              display: 'flex',
              'align-items': 'baseline',
              gap: '16px',
              'font-size': '25px',
            }}
          >
            <span class={e().purple ? 'purple' : ''}>{e().recipe}</span>
            <span style={{ color: '#ddd' }}>3:2 L</span>
          </div>
        }
      >
        <div
          class="hudpill ov-md"
          style={{
            display: 'flex',
            'align-items': 'center',
            gap: '8px',
            'font-size': '18px',
            'font-weight': '500',
            color: '#f2f2f2',
          }}
        >
          <span>{e().recipe}</span>
          <span style={{ color: '#e0e0e0' }}>· 3:2 L</span>
        </div>
      </Show>
    </div>
  );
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
      <Show when={!b().clean}>
        <div class="scrimT" />
        <div class="scrimB" style={b().hud?.tall ? { height: '220px' } : undefined} />
      </Show>
      <Show when={b().button}>
        {(btn) => (
          <div
            class="abs mbtn"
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
            <Show when={hud().movie}>{(m) => <MovieBar m={m()} />}</Show>
            <Hud h={hud()} />
            <Show when={b().strip}>{(s) => <Strip s={s()} />}</Show>
            <Show when={b().hist}>{(h) => <Hist h={h()} />}</Show>
            <Show when={hud().exposure}>{(e) => <HudBottom h={hud()} e={e()} />}</Show>
          </>
        )}
      </Show>
    </>
  );
}

function InfoBody(props: { b: SingleInfoBody }) {
  const b = () => props.b;
  const rows = () => b().rows;
  return (
    <>
      <Canvas />
      <Title
        right={
          <span style={{ display: 'inline-flex', 'align-items': 'center', gap: '12px' }}>
            <Show when={b().lock}>
              <Html html={b().lock} />
            </Show>
            <Show when={b().marks}>
              <Html html={b().marks} />
            </Show>
            <span style={{ 'font-size': '18px', color: '#aaa' }}>{b().date}</span>
          </span>
        }
      >
        <span style={{ display: 'inline-flex', 'align-items': 'center', 'letter-spacing': '1px' }}>
          {b().no}
          <Show when={b().stack}>
            {(s) => (
              <span
                class="chip"
                data-t="chip"
                style={{
                  'font-size': '17px',
                  padding: '0 8px',
                  'margin-left': '14px',
                  'letter-spacing': '1px',
                }}
              >
                <Html html={ICONS.stack('#fff', 16)} />
                <span>{s()}</span>
              </span>
            )}
          </Show>
        </span>
      </Title>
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
        <div
          style={{
            display: 'flex',
            gap: '14px',
            'font-size': `${b().col.size}px`,
            'white-space': 'nowrap',
          }}
        >
          <span>{b().ss}</span>
          <span>{b().f}</span>
          <span>{b().iso}</span>
          <span>{b().ev}</span>
        </div>
        <div
          style={{
            display: 'flex',
            'align-items': 'baseline',
            'justify-content': 'space-between',
            gap: '10px',
            'font-size': '17.5px',
            color: '#bbb',
          }}
        >
          <span
            style={{ 'white-space': 'nowrap', overflow: 'hidden', 'text-overflow': 'ellipsis' }}
          >
            {`${b().lens} · `}
            <span style={{ color: '#ddd' }}>{b().fl}</span>
          </span>
          <span
            style={{
              'font-size': '15px',
              color: '#999',
              'letter-spacing': '.4px',
              'white-space': 'nowrap',
            }}
          >
            {b().mode}
          </span>
        </div>
        <div
          style={{
            display: 'flex',
            'align-items': 'center',
            'justify-content': 'space-between',
            gap: '10px',
            'font-size': '17px',
            color: '#bbb',
            'white-space': 'nowrap',
          }}
        >
          <span style={{ overflow: 'hidden', 'text-overflow': 'ellipsis' }}>
            {`3:2 L · ${b().quality} · ${b().drive}`}
          </span>
          <span>
            <Show when={b().stars}>
              <Html html={b().stars} />
            </Show>
          </span>
        </div>
      </div>
      <div
        class="abs info-sec"
        style={{
          left: '20px',
          top: `${b().secTop}px`,
          width: '680px',
          'border-top': '1px solid #2c2c2c',
          'padding-top': '8px',
        }}
      >
        <div style={{ display: 'flex', 'align-items': 'center', gap: '8px' }}>
          <For each={b().tabs}>
            {(name, idx) => (
              <span
                data-infopage={idx()}
                style={{
                  cursor: 'pointer',
                  padding: '1px 7px',
                  'border-radius': '3px',
                  'font-size': '15px',
                  'letter-spacing': '.8px',
                  ...(idx() === b().page
                    ? { background: '#e6e6e6', color: '#111', 'font-weight': '600' }
                    : { color: '#999' }),
                }}
              >
                {name}
              </span>
            )}
          </For>
          <Show when={b().recipe !== null}>
            <span style={{ 'font-size': '18px', color: '#f0f0f0', 'margin-left': '4px' }}>
              {b().recipe}
            </span>
            <Show when={b().slotTag}>
              {(t) => (
                <span
                  style={{
                    padding: '0 6px',
                    'border-radius': '3px',
                    border: '1px solid #4a4a4a',
                    color: '#bbb',
                    'font-size': '13.5px',
                    'letter-spacing': '.5px',
                  }}
                >
                  {`IN ${t()}`}
                </span>
              )}
            </Show>
          </Show>
          <span
            style={{
              'margin-left': 'auto',
              'font-size': '15px',
              color: '#999',
              'letter-spacing': '.5px',
            }}
          >
            {`OK ${b().page + 1}/3`}
          </span>
        </div>
        <div
          class="info-grid"
          style={{
            display: 'grid',
            'grid-template-columns': 'repeat(3,minmax(0,1fr))',
            'column-gap': '22px',
            'row-gap': '6px',
            'margin-top': '8px',
          }}
        >
          <For each={rows()}>
            {(r) => (
              <div
                style={{
                  display: 'flex',
                  'justify-content': 'space-between',
                  'font-size': '17.5px',
                  'border-bottom': '1px solid #262626',
                  'padding-bottom': '3px',
                }}
              >
                <span style={{ color: '#9a9a9a' }}>{r.k}</span>
                <span style={{ color: r.color }}>{r.v}</span>
              </div>
            )}
          </For>
        </div>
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
