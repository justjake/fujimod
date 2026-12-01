/* The film's own tools, each a narrow sheet beside the picture: an Editor
   drawn across the top (the curve, the color wheel, the mixer's scope, the
   tone bands), then the same values as rows the keys step. A finger drags
   the drawing; OK goes inside it for the keys. */
import { createSignal } from 'solid-js';

import { menuScreen } from '../../../design/kit/menu';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { Item, Setting } from '../../../design/kit/terms';
import {
  CurveGraph,
  ColorWheel,
  Scope,
  ToneGraph,
} from '../../../docs/design/custom-settings-editor/film-tools';
import {
  BAND_NAMES,
  curveKnots,
  curveTilt,
  fmtStep,
  setCurveData,
  type CurveChannel,
  type Film,
} from '../../../docs/design/custom-settings-editor/model';
import { useHistogram, type Shot } from '../../../docs/design/custom-settings-editor/picture';

export type FilmTool = 'curve' | 'color' | 'mix' | 'bands';

export const FILM_TOOLS: { id: FilmTool; name: string }[] = [
  { id: 'curve', name: 'TONE CURVE' },
  { id: 'color', name: 'COLOR' },
  { id: 'mix', name: 'MIX' },
  { id: 'bands', name: 'TONE BANDS' },
];

/** Whether a tool's values differ between two films. */
export function toolEdited(tool: FilmTool, a: Film, b: Film): boolean {
  const pick = (f: Film) => {
    switch (tool) {
      case 'curve':
        return [f.knots, f.tilt, f.channelKnots, f.channelTilt];
      case 'color':
        return [f.saturation, f.hue, f.warmth];
      case 'mix':
        return [f.primaries, f.matrix];
      case 'bands':
        return f.bands;
    }
  };
  return JSON.stringify(pick(a)) !== JSON.stringify(pick(b));
}

export interface FilmToolContext {
  screens: Screens;
  film: () => Film;
  /** The film as the simulation draws it, for each tool's RESET. */
  stock: () => Film;
  set: (film: Film) => void;
  shot: () => Shot;
}

const WIDTH = 284;
const range = (from: number, to: number, step: number) =>
  Array.from({ length: Math.round((to - from) / step) + 1 }, (_, i) => from + i * step);

/** A row stepping one number of the film. */
function numberRow(
  id: string,
  label: string,
  steps: number[],
  value: number,
  set: (value: number) => void,
): Setting {
  const index = Math.max(
    0,
    steps.findIndex((s) => s >= value),
  );
  return {
    term: 'setting',
    id,
    label,
    value: {
      kind: 'steps',
      steps: steps.map(fmtStep),
      index,
      zero: Math.max(0, steps.indexOf(0)),
    },
    set: (i) => set(steps[i as number]),
  };
}

const resetRow = (c: FilmToolContext, tool: FilmTool, apply: (stock: Film) => Film): Item => ({
  term: 'action',
  id: 'reset',
  label: 'RESET',
  follows: 'done',
  disabled: !toolEdited(tool, c.film(), c.stock()),
  run: () => c.set(apply(c.stock())),
});

function curveTool(c: FilmToolContext): Screen {
  const opened = c.film();
  const [channel, setChannel] = createSignal<CurveChannel>('all');
  const [knot, setKnot] = createSignal(4);
  const histogram = useHistogram(c.shot);
  const CHANNELS: CurveChannel[] = ['all', 'r', 'g', 'b'];
  const nudge = (by: number) => {
    const f = c.film();
    const knots = [...curveKnots(f, channel())];
    knots[knot()] = Math.max(0, Math.min(1, knots[knot()] + by));
    c.set(setCurveData(f, channel(), knots, curveTilt(f, channel())));
  };
  return menuScreen({
    screens: c.screens,
    presentation: 'sheet',
    room: 'column',
    declare: () => ({
      title: 'TONE CURVE',
      sections: [
        {
          items: [
            {
              term: 'setting',
              id: 'curve',
              label: 'CURVE',
              value: {
                kind: 'figure',
                rows: 4,
                draw: (state) => (
                  <CurveGraph
                    film={c.film()}
                    opened={opened}
                    channel={channel()}
                    histogram={histogram()}
                    width={WIDTH}
                    height={160}
                    focus={knot()}
                    bend={false}
                    set={c.set}
                    focusKnot={setKnot}
                    active={state.inside}
                  />
                ),
                key: (key) => {
                  if (key === 'left' || key === 'right')
                    setKnot((k) => Math.max(0, Math.min(9, k + (key === 'right' ? 1 : -1))));
                  else if (key === 'up' || key === 'rear+') nudge(0.01);
                  else if (key === 'down' || key === 'rear-') nudge(-0.01);
                  else return false;
                  return true;
                },
                legend: [
                  { cap: 'left-right', label: 'POINT' },
                  { cap: 'up-down', label: 'MOVE' },
                ],
              },
              set: () => {},
            },
            {
              term: 'setting',
              id: 'channel',
              label: 'CHANNEL',
              value: {
                kind: 'choices',
                choices: ['RGB', 'R', 'G', 'B'].map((name) => ({ name })),
                index: CHANNELS.indexOf(channel()),
              },
              set: (i) => setChannel(CHANNELS[i as number]),
            },
            resetRow(c, 'curve', (stock) => ({
              ...c.film(),
              knots: stock.knots,
              tilt: stock.tilt,
              channelKnots: stock.channelKnots,
              channelTilt: stock.channelTilt,
            })),
          ],
        },
      ],
    }),
  });
}

function colorTool(c: FilmToolContext): Screen {
  return menuScreen({
    screens: c.screens,
    presentation: 'sheet',
    room: 'column',
    declare: () => {
      const f = c.film();
      return {
        title: 'COLOR',
        sections: [
          {
            items: [
              {
                term: 'setting',
                id: 'wheel',
                label: 'WHEEL',
                value: {
                  kind: 'figure',
                  rows: 4,
                  draw: () => <ColorWheel film={c.film()} set={c.set} />,
                  key: (key) => {
                    const by =
                      key === 'right' || key === 'rear+'
                        ? 5
                        : key === 'left' || key === 'rear-'
                          ? -5
                          : 0;
                    const up = key === 'up' ? 5 : key === 'down' ? -5 : 0;
                    if (!by && !up) return false;
                    const film = c.film();
                    c.set({
                      ...film,
                      hue: (film.hue + by + 360) % 360,
                      saturation: Math.max(-100, Math.min(100, film.saturation + up)),
                    });
                    return true;
                  },
                  legend: [
                    { cap: 'left-right', label: 'HUE' },
                    { cap: 'up-down', label: 'SATURATION' },
                  ],
                },
                set: () => {},
              },
              numberRow('saturation', 'SATURATION', range(-100, 100, 5), f.saturation, (v) =>
                c.set({ ...c.film(), saturation: v }),
              ),
              numberRow('hue', 'HUE', range(0, 355, 5), f.hue, (v) =>
                c.set({ ...c.film(), hue: v }),
              ),
              numberRow('warmth', 'WARMTH', range(-100, 100, 5), f.warmth, (v) =>
                c.set({ ...c.film(), warmth: v }),
              ),
              resetRow(c, 'color', (stock) => ({
                ...c.film(),
                saturation: stock.saturation,
                hue: stock.hue,
                warmth: stock.warmth,
              })),
            ],
          },
        ],
      };
    },
  });
}

function mixTool(c: FilmToolContext): Screen {
  const [chosen, setChosen] = createSignal(0);
  const primary = (i: number, part: 'hue' | 'sat', v: number) => {
    const f = c.film();
    const primaries = f.primaries.map((p, j) => (j === i ? { ...p, [part]: v } : p));
    c.set({ ...f, primaries, matrix: undefined });
  };
  return menuScreen({
    screens: c.screens,
    presentation: 'sheet',
    room: 'column',
    declare: () => {
      const f = c.film();
      const rows: Item[] = ['R', 'G', 'B'].flatMap((name, i) => [
        numberRow(`hue:${i}`, `${name} HUE`, range(-30, 30, 1), f.primaries[i].hue, (v) =>
          primary(i, 'hue', v),
        ),
        numberRow(`sat:${i}`, `${name} SATURATION`, range(-100, 100, 5), f.primaries[i].sat, (v) =>
          primary(i, 'sat', v),
        ),
      ]);
      return {
        title: 'MIX',
        sections: [
          {
            items: [
              {
                term: 'setting',
                id: 'scope',
                label: 'PRIMARIES',
                value: {
                  kind: 'figure',
                  rows: 5,
                  draw: () => (
                    <Scope
                      film={c.film()}
                      shot={c.shot()}
                      chosen={chosen()}
                      choose={setChosen}
                      set={c.set}
                    />
                  ),
                  key: (key) => {
                    const i = chosen();
                    const p = c.film().primaries[i];
                    if (key === 'front-' || key === 'front+')
                      setChosen((n) => (n + (key === 'front+' ? 1 : 2)) % 3);
                    else if (key === 'left' || key === 'right')
                      primary(
                        i,
                        'hue',
                        Math.max(-30, Math.min(30, p.hue + (key === 'right' ? 1 : -1))),
                      );
                    else if (key === 'up' || key === 'down')
                      primary(
                        i,
                        'sat',
                        Math.max(-100, Math.min(100, p.sat + (key === 'up' ? 5 : -5))),
                      );
                    else return false;
                    return true;
                  },
                  legend: [
                    { cap: 'front', label: 'PRIMARY' },
                    { cap: 'left-right', label: 'HUE' },
                    { cap: 'up-down', label: 'SAT.' },
                  ],
                },
                set: () => {},
              },
              ...rows,
              resetRow(c, 'mix', (stock) => ({
                ...c.film(),
                primaries: stock.primaries,
                matrix: stock.matrix,
              })),
            ],
          },
        ],
      };
    },
  });
}

function bandsTool(c: FilmToolContext): Screen {
  const opened = c.film();
  const [band, setBand] = createSignal(2);
  const setBandValue = (i: number, v: number) => {
    const f = c.film();
    c.set({ ...f, bands: f.bands.map((b, j) => (j === i ? v : b)) });
  };
  return menuScreen({
    screens: c.screens,
    presentation: 'sheet',
    room: 'column',
    declare: () => {
      const f = c.film();
      return {
        title: 'TONE BANDS',
        sections: [
          {
            items: [
              {
                term: 'setting',
                id: 'graph',
                label: 'BANDS',
                value: {
                  kind: 'figure',
                  rows: 3,
                  draw: (state) => (
                    <ToneGraph
                      film={c.film()}
                      opened={opened}
                      width={WIDTH}
                      height={110}
                      band={band()}
                      inside={state.inside}
                      set={c.set}
                      focusBand={setBand}
                    />
                  ),
                  key: (key) => {
                    if (key === 'left' || key === 'right')
                      setBand((b) => Math.max(0, Math.min(4, b + (key === 'right' ? 1 : -1))));
                    else if (key === 'up' || key === 'down')
                      setBandValue(
                        band(),
                        Math.max(
                          -100,
                          Math.min(100, c.film().bands[band()] + (key === 'up' ? 5 : -5)),
                        ),
                      );
                    else return false;
                    return true;
                  },
                  legend: [
                    { cap: 'left-right', label: 'BAND' },
                    { cap: 'up-down', label: 'LEVEL' },
                  ],
                },
                set: () => {},
              },
              ...BAND_NAMES.map((name, i) =>
                numberRow(`band:${i}`, name, range(-100, 100, 5), f.bands[i], (v) =>
                  setBandValue(i, v),
                ),
              ),
              resetRow(c, 'bands', (stock) => ({ ...c.film(), bands: stock.bands })),
            ],
          },
        ],
      };
    },
  });
}

/** A film tool's sheet, as narrow as the editor's column. */
export function filmToolScreen(tool: FilmTool, c: FilmToolContext): Screen {
  const screen =
    tool === 'curve'
      ? curveTool(c)
      : tool === 'color'
        ? colorTool(c)
        : tool === 'mix'
          ? mixTool(c)
          : bandsTool(c);
  return { ...screen, width: 360 };
}
