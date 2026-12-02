/* FRAMING GUIDELINE: the guides the framing guideline mod draws in the
   camera's live view, in its order, drawn over a crop's frame. Geometry
   follows the mod: GRID 9 and GRID 24 divide the frame equally, HD FRAMING
   marks its 16:9 band, GOLDEN RATIO divides it at 0.382, a GOLDEN SPIRAL
   fills the largest golden rectangle centered in it, and DYNAMIC SYMMETRY
   draws both diagonals, the four reciprocals, the lines through the four
   eyes and a dot on each eye. */
import { For, Show } from 'solid-js';

export const GUIDES = [
  { id: 'none', name: 'NONE' },
  { id: 'grid9', name: 'GRID 9' },
  { id: 'grid24', name: 'GRID 24' },
  { id: 'hd', name: 'HD FRAMING' },
  { id: 'golden', name: 'GOLDEN RATIO' },
  { id: 'spiral-bl', name: 'GOLDEN SPIRAL - BOTTOM LEFT' },
  { id: 'spiral-br', name: 'GOLDEN SPIRAL - BOTTOM RIGHT' },
  { id: 'spiral-tl', name: 'GOLDEN SPIRAL - TOP LEFT' },
  { id: 'spiral-tr', name: 'GOLDEN SPIRAL - TOP RIGHT' },
  { id: 'symmetry', name: 'DYNAMIC SYMMETRY' },
] as const;
export type GuideId = (typeof GUIDES)[number]['id'];

type Line = [number, number, number, number];
interface Shapes {
  lines: Line[];
  /** Areas outside the guide's band, shaded. */
  shade: [number, number, number, number][];
  curve: [number, number][];
  dots: [number, number][];
}

const PHI = (1 + Math.sqrt(5)) / 2;

function grid(w: number, h: number, columns: number, rows: number): Line[] {
  const lines: Line[] = [];
  for (let k = 1; k < columns; k++) lines.push([(w * k) / columns, 0, (w * k) / columns, h]);
  for (let k = 1; k < rows; k++) lines.push([0, (h * k) / rows, w, (h * k) / rows]);
  return lines;
}

/** The mod's square construction and quarter-circle spiral in a golden
 * rectangle, with y up as the mod draws it, then placed in screen
 * coordinates. */
function spiral(w: number, h: number, corner: 'bl' | 'br' | 'tl' | 'tr'): Shapes {
  let sw = w;
  let sh = w / PHI;
  if (w / h >= PHI) {
    sh = h;
    sw = h * PHI;
  }
  const left = (w - sw) / 2;
  const top = (h - sh) / 2;
  const base = { w: 640, h: 640 / PHI };
  let x = 0;
  let y = 0;
  let rw = base.w;
  let rh = base.h;
  const dividers: Line[] = [];
  const curve: [number, number][] = [];
  const directions = ['right', 'top', 'left', 'bottom'] as const;
  for (let index = 0; index < 11; index++) {
    const side = Math.min(rw, rh);
    let center: [number, number];
    let start: number;
    switch (directions[index % 4]) {
      case 'right':
        dividers.push([x + rw - side, y, x + rw - side, y + rh]);
        center = [x + rw - side, y];
        start = 0;
        rw -= side;
        break;
      case 'top':
        dividers.push([x, y + rh - side, x + rw, y + rh - side]);
        center = [x + rw, y + rh - side];
        start = Math.PI / 2;
        rh -= side;
        break;
      case 'left':
        dividers.push([x + side, y, x + side, y + rh]);
        center = [x + side, y + rh];
        start = Math.PI;
        x += side;
        rw -= side;
        break;
      default:
        dividers.push([x, y + side, x + rw, y + side]);
        center = [x, y + side];
        start = -Math.PI / 2;
        y += side;
        rh -= side;
    }
    for (let step = curve.length ? 1 : 0; step <= 12; step++) {
      const angle = start + ((Math.PI / 2) * step) / 12;
      curve.push([center[0] + side * Math.cos(angle), center[1] + side * Math.sin(angle)]);
    }
    if (Math.min(rw, rh) < 3) break;
  }
  /* The mod's bottom left is the construction as drawn with y up; the other
     corners reflect it across the frame's axes. */
  const mirrorX = corner === 'br' || corner === 'tr';
  const mirrorY = corner === 'tl' || corner === 'tr';
  const place = (px: number, py: number): [number, number] => {
    let u = px / base.w;
    let v = py / base.h;
    if (mirrorX) u = 1 - u;
    if (mirrorY) v = 1 - v;
    return [left + u * sw, top + (1 - v) * sh];
  };
  const border: Line[] = [
    [0, 0, base.w, 0],
    [base.w, 0, base.w, base.h],
    [base.w, base.h, 0, base.h],
    [0, base.h, 0, 0],
  ];
  return {
    lines: [...border, ...dividers].map(([x0, y0, x1, y1]) => [...place(x0, y0), ...place(x1, y1)]),
    shade: [],
    curve: curve.map(([px, py]) => place(px, py)),
    dots: [],
  };
}

function symmetry(w: number, h: number): Shapes {
  const diagonal = w * w + h * h;
  /* A reciprocal from a corner meets the long side opposite it. */
  const nearX = w >= h ? (h * h) / w : w;
  const nearY = w >= h ? h : (w * w) / h;
  const farX = w - nearX;
  const farY = h - nearY;
  /* Each eye is a corner's foot on the other diagonal. */
  const ex = [(w * h * h) / diagonal, w - (w * h * h) / diagonal];
  const ey = [(h * h * h) / diagonal, h - (h * h * h) / diagonal];
  return {
    lines: [
      [0, 0, w, h],
      [w, 0, 0, h],
      [0, 0, nearX, nearY],
      [w, 0, farX, nearY],
      [0, h, nearX, farY],
      [w, h, farX, farY],
      [ex[0], 0, ex[0], h],
      [ex[1], 0, ex[1], h],
      [0, ey[0], w, ey[0]],
      [0, ey[1], w, ey[1]],
    ],
    shade: [],
    curve: [],
    dots: [
      [ex[0], ey[0]],
      [ex[1], ey[0]],
      [ex[0], ey[1]],
      [ex[1], ey[1]],
    ],
  };
}

export function guideShapes(id: GuideId, w: number, h: number): Shapes {
  const only = (lines: Line[], shade: Shapes['shade'] = []): Shapes => ({
    lines,
    shade,
    curve: [],
    dots: [],
  });
  switch (id) {
    case 'none':
      return only([]);
    case 'grid9':
      return only(grid(w, h, 3, 3));
    case 'grid24':
      return only(grid(w, h, 6, 4));
    case 'hd': {
      if (w / h > 16 / 9) {
        const side = (w - (h * 16) / 9) / 2;
        return only(
          [
            [side, 0, side, h],
            [w - side, 0, w - side, h],
          ],
          [
            [0, 0, side, h],
            [w - side, 0, side, h],
          ],
        );
      }
      const strip = (h - (w * 9) / 16) / 2;
      return only(
        [
          [0, strip, w, strip],
          [0, h - strip, w, h - strip],
        ],
        [
          [0, 0, w, strip],
          [0, h - strip, w, strip],
        ],
      );
    }
    case 'golden': {
      const x = w * (1 - 1 / PHI);
      const y = h * (1 - 1 / PHI);
      return only([
        [x, 0, x, h],
        [w - x, 0, w - x, h],
        [0, y, w, y],
        [0, h - y, w, h - y],
      ]);
    }
    case 'symmetry':
      return symmetry(w, h);
    default:
      return spiral(w, h, id.slice('spiral-'.length) as 'bl' | 'br' | 'tl' | 'tr');
  }
}

/** A guide's lines in a `w` by `h` box. */
export function GuideLines(props: {
  id: GuideId;
  w: number;
  h: number;
  ink: string;
  /** Line width, in the box's pixels. */
  stroke: number;
  /** The color shading outside a band. */
  shade: string;
  dot: number;
}) {
  const shapes = () => guideShapes(props.id, props.w, props.h);
  return (
    <svg
      class="pointer-events-none absolute left-0 top-0 overflow-visible"
      width={props.w}
      height={props.h}
      viewBox={`0 0 ${props.w} ${props.h}`}
      aria-hidden="true"
    >
      <For each={shapes().shade}>
        {([x, y, w, h]) => (
          <rect x={x} y={y} width={w} height={h} fill={props.shade} fill-opacity={0.45} />
        )}
      </For>
      <g stroke={props.ink} stroke-width={props.stroke} fill="none">
        <For each={shapes().lines}>
          {([x1, y1, x2, y2]) => <line x1={x1} y1={y1} x2={x2} y2={y2} />}
        </For>
        <Show when={shapes().curve.length > 0}>
          <polyline
            points={shapes()
              .curve.map((p) => p.join(','))
              .join(' ')}
          />
        </Show>
      </g>
      <For each={shapes().dots}>
        {([x, y]) => <circle cx={x} cy={y} r={props.dot} fill={props.ink} />}
      </For>
    </svg>
  );
}

/** A guide's pictogram: a 3:2 frame with the guide in it, as the camera's
 * FRAMING GUIDELINE popup shows each choice. */
export function GuideArt(props: { id: GuideId; ink: string }) {
  const W = 33;
  const H = 22;
  return (
    <span class="relative block" style={{ width: `${W + 3}px`, height: `${H + 3}px` }}>
      <span
        class="absolute rounded-[1px]"
        style={{
          left: '0.5px',
          top: '0.5px',
          width: `${W + 2}px`,
          height: `${H + 2}px`,
          border: `1.5px solid ${props.ink}`,
        }}
      />
      <span class="absolute" style={{ left: '1.5px', top: '1.5px' }}>
        <GuideLines
          id={props.id}
          w={W}
          h={H}
          ink={props.ink}
          stroke={1}
          shade={props.ink}
          dot={1.4}
        />
      </span>
    </span>
  );
}
