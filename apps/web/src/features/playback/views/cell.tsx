/* One thumbnail, as the library draws it on the camera and on a phone,
   tablet or desktop: the picture, a stack's layers or folded corner, and
   the marks and badges over it. */
import { For, Show } from 'solid-js';

import { ICONS, sceneHtml } from '../icons';
import { fmtDur } from '../sample-card';
import type { Photo, ThumbInfoMode } from '../types';
import { Html } from './parts';

/** Something drawn over a thumbnail, placed by its inline `pos` style. */
export interface LibOverlay {
  pos: string;
  badge?: boolean;
  aria?: string;
  /** Markup of an icon in front of the text. */
  icon?: string;
  /** Text inside its own span, after the icon. */
  span?: string;
  /** Bare text. */
  text?: string;
  /** A round mark of this color. */
  dot?: string;
  /** Markup of the pick or reject mark. */
  marks?: string;
  /** The empty circle of a frame nobody picked. */
  open?: boolean;
}

/** One thumbnail. */
export interface LibCell {
  w: number;
  h: number;
  /** The picture, as the engine draws it. */
  scene: string;
  /** Layers behind the thumbnail, for a stack. */
  layers: boolean;
  dim: boolean;
  /** The folded corner of a stack in a grid without layers; its size. */
  fold: number;
  overlays: readonly LibOverlay[];
}

/** A frame's pick or reject mark; `pop` while it was just set. */
export function marksHtml(p: Photo, pop = false): string {
  const cls = pop ? ' bpop' : '';
  if (p.rejected) return `<span class="rej${cls}" aria-label="Reject">${ICONS.x()}</span>`;
  if (p.picked) return `<span class="pick${cls}" aria-label="Picked">${ICONS.check()}</span>`;
  return '';
}

export interface ThumbOf {
  /** The frame shown: the frame itself, or a stack's key frame. */
  photo: Photo;
  /** The stack it stands for, and its frames. */
  stack: { short: string; frames: readonly Photo[] } | null;
  /** How much the thumbnails tell. */
  info: ThumbInfoMode;
  /** A stack is drawn with layers behind it rather than a folded corner. */
  layers: boolean;
  /** Thumbnails too small for words, or for anything but a dot. */
  small: boolean;
  tiny: boolean;
  /** Shown softly: a frame of a group nobody picked from. */
  unpicked?: boolean;
  /** The pick or reject mark was just set. */
  pop?: boolean;
  /** Chosen for the selection's actions. */
  chosen?: boolean;
  /** The version it shows, by name. */
  version?: string;
  /** Versions besides the original. */
  versions?: number;
}

/** A thumbnail's drawing at `w` by `h`. */
export function thumbCell(t: ThumbOf, w: number, h: number): LibCell {
  const { photo: p, stack, info } = t;
  const soft = Boolean(t.unpicked);
  const overlays: LibOverlay[] = [];
  const fold = stack && !t.layers ? (t.tiny ? 10 : 14) : 0;
  if (info !== 'OFF' && !t.tiny) {
    if (stack) {
      const np = stack.frames.filter((f) => f.picked).length;
      overlays.push({
        pos: 'left:5px;bottom:5px',
        badge: true,
        icon: ICONS.stack('#fff', 13),
        span: `${info === 'ALL' && !t.small ? `${stack.short} ` : ''}${stack.frames.length}`,
      });
      if (np) {
        overlays.push(
          info === 'ALL' && !t.small
            ? {
                pos: 'right:5px;top:5px',
                badge: true,
                aria: `${np} picked`,
                icon: ICONS.check('#38d18f', 12),
                span: String(np),
              }
            : { pos: `right:${t.layers ? 6 : 18}px;top:5px`, dot: '#26ba7b' },
        );
      }
    } else {
      if (p.type === 'movie') {
        overlays.push({
          pos: 'left:5px;bottom:5px',
          badge: true,
          text: t.small ? 'MOV' : `MOV ${fmtDur(p.dur)}`,
        });
      }
      if (soft && !t.small) {
        overlays.push({ pos: 'left:5px;bottom:5px', badge: true, text: 'UNPICKED' });
      }
      if (t.small || info === 'MARKS') {
        if (p.rejected) overlays.push({ pos: 'right:5px;top:5px', dot: '#e0444e' });
        else if (p.picked) overlays.push({ pos: 'right:5px;top:5px', dot: '#26ba7b' });
      } else {
        const m = marksHtml(p, t.pop);
        if (m) overlays.push({ pos: 'right:5px;top:5px', marks: m });
        else if (soft) overlays.push({ pos: 'right:5px;top:5px', open: true });
      }
      if (p.rating && info === 'ALL' && !t.small) {
        overlays.push({ pos: 'left:5px;top:5px', badge: true, text: `★${p.rating}` });
      }
    }
    if (t.version) {
      overlays.push({ pos: 'right:5px;bottom:5px', badge: true, text: t.version });
    } else if (t.versions && !t.small) {
      overlays.push({ pos: 'right:5px;bottom:5px', badge: true, text: `${t.versions} V` });
    }
  } else if (t.tiny && info !== 'OFF' && !stack && (p.picked || p.rejected)) {
    overlays.push({
      pos: 'right:3px;top:3px;transform:scale(.8)',
      dot: p.rejected ? '#e0444e' : '#26ba7b',
    });
  }
  if (t.chosen) {
    overlays.push({
      pos: 'left:50%;top:50%;transform:translate(-50%,-50%)',
      marks: `<span class="chosen" aria-label="Chosen">${ICONS.check()}</span>`,
    });
  }
  return {
    w,
    h,
    scene: sceneHtml(p, 'inset:0'),
    layers: Boolean(stack && t.layers),
    dim: (p.rejected && !stack) || soft,
    fold,
    overlays,
  };
}

export function Dot(props: { color: string }) {
  return (
    <span
      style={`display:inline-block;width:9px;height:9px;border-radius:50%;background:${props.color};box-shadow:0 1px 2px rgba(0,0,0,.65),inset 0 0 0 1px rgba(255,255,255,.22)`}
    />
  );
}

export function Cell(props: { cell: LibCell }) {
  const c = () => props.cell;
  return (
    <div style={`position:relative;width:${c().w}px;height:${c().h}px`}>
      <Show when={c().layers}>
        <div
          style={`position:absolute;left:10px;top:-8px;width:${c().w - 20}px;height:${c().h}px;background:#3b3b3b`}
        />
        <div
          style={`position:absolute;left:5px;top:-4px;width:${c().w - 10}px;height:${c().h}px;background:#5a5a5a`}
        />
      </Show>
      <div style="position:absolute;inset:0;overflow:hidden">
        <Html html={c().scene} />
        <Show when={c().dim}>
          <div style="position:absolute;inset:0;background:rgba(0,0,0,.52)" />
        </Show>
      </div>
      <Show when={c().fold}>
        <div
          style={`position:absolute;right:0;top:0;border-style:solid;border-width:0 ${c().fold}px ${c().fold}px 0;border-color:transparent #fff transparent transparent;filter:drop-shadow(0 0 1px #000)`}
        />
      </Show>
      <For each={c().overlays}>
        {(o) => (
          <div
            class={o.badge ? 'badge' : undefined}
            aria-label={o.aria}
            style={`position:absolute;${o.pos}`}
          >
            <Show when={o.icon}>{(icon) => <Html html={icon()} />}</Show>
            <Show when={o.span !== undefined}>
              <span>{o.span}</span>
            </Show>
            {o.text}
            <Show when={o.dot}>{(color) => <Dot color={color()} />}</Show>
            <Show when={o.marks}>{(m) => <Html html={m()} />}</Show>
            <Show when={o.open}>
              <div class="open" />
            </Show>
          </div>
        )}
      </For>
    </div>
  );
}
