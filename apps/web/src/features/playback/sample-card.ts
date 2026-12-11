import {
  BASE_RECIPE,
  CLARITY_STEPS,
  LEVELS,
  NEUTRAL_RECIPE,
  NR_LEVELS,
  type RecipeValues,
} from './editor/model';
import type {
  CardSettings,
  CustomSlot,
  DemoOptions,
  FilmSim,
  GroupKind,
  GroupSettingKey,
  Photo,
  PhotoGroup,
  SceneKind,
  Session,
} from './types';

export const pad2 = (n: number): string => String(n).padStart(2, '0');
/** The sample SD card's month: November 2026, whose first day is the
 * seventh weekday from Monday. */
export const SAMPLE_MONTH = { name: 'NOVEMBER', year: 2026, index: 10, days: 30, lead: 6 };
export const dayOf = (abs: number): number => Math.floor(abs / 86400);
export const hm = (abs: number): string => {
  const m = Math.floor(abs / 60) % 1440;
  return `${pad2(Math.floor(m / 60))}:${pad2(m % 60)}`;
};
export const hms = (abs: number): string => `${hm(abs)}:${pad2(abs % 60)}`;
export const dateOf = (p: Photo): string => `${dayOf(p.abs)}.11.2026  ${hms(p.abs)}`;
export const dayLabel = (d: number): string =>
  d === 28 ? 'TODAY' : d === 27 ? 'YESTERDAY' : `NOV ${d}`;
export const sessionHead = (s: Session): string => {
  const d1 = dayOf(s.start);
  const d2 = dayOf(s.end);
  if (d1 === d2) return `${dayLabel(d1)} · ${hm(s.start)} – ${hm(s.end)}`;
  return `${dayLabel(d1)} ${hm(s.start)} – ${dayLabel(d2)} ${hm(s.end)}`;
};
export const fno = (p: Pick<Photo, 'no' | 'folder'>): string =>
  `${p.folder ?? 100}-${String(p.no).padStart(4, '0')}`;
export const fmtDur = (s: number): string => `${Math.floor(s / 60)}:${pad2(Math.floor(s % 60))}`;
export const mb = (list: readonly Photo[]): number =>
  list.reduce((a, p) => a + (p.jpeg ? 13 : 0) + (p.raw ? 24 : 0), 0);

export function fileKind(p: Photo): string {
  if (p.type === 'movie') return 'MOVIE';
  if (p.jpeg && p.raw) return 'JPEG+RAW';
  if (p.raw) return 'RAW ONLY';
  return 'JPEG';
}

export function defaultSettings(): CardSettings {
  return {
    grouped: true,
    bursts: true,
    brackets: true,
    interval: true,
    gap: 30,
    keyMode: 'FIRST PICK',
    cols: 4,
    thumb: '3:2',
    spacing: 'TIGHT',
    info: 'MARKS',
    heads: 'SESSION',
    order: 'BOTTOM',
  };
}

export function defaultOptions(cssPpi = 96): DemoOptions {
  return {
    theme: 'playback-black',
    layout: 'tabs',
    railHide: false,
    header: true,
    vignette: false,
    hudStyle: 'soft',
    histOverlayMode: 'combined',
    groupEditMode: 'ingroup',
    recipeStyle: 'neutral',
    screenSize: 'fit',
    cssPpi,
    groupToggle: 'fn',
    qStack: 'drawer',
    stackGuard: 'safe',
    menuNav: 'selector',
    gridTiers: '4step',
    daysView: 'calendar',
    cmpFit: true,
    cullFlow: true,
    blinkies: true,
  };
}

export function defaultLiveSlots(): Record<CustomSlot, string> {
  return {
    C1: 'Tri-X 400',
    C2: 'Velvia Sunset',
    C3: 'Kodachrome 64',
    C4: 'Portra 400',
    C5: 'Night Neutral',
    C6: '',
    C7: '',
  };
}

const lv = (n: number) => LEVELS.indexOf(n);
const cl = (n: number) => CLARITY_STEPS.indexOf(n);
const nr = (n: number | string) => NR_LEVELS.indexOf(n);

/** A recipe on the sample SD card: its film, who made it and its values. */
export interface RecipePreset {
  filmId: string;
  author: string;
  recipe: RecipeValues;
}

/** The sample SD card's recipes, by the name its shots and slots carry. */
export const RECIPE_PRESETS: Record<string, RecipePreset> = {
  'Kodachrome 64': {
    filmId: 'classic-chrome',
    author: 'FujiXWeekly',
    recipe: {
      ...BASE_RECIPE,
      dr: 2,
      highlight: lv(-1),
      shadow: lv(1),
      color: lv(1),
      chrome: 2,
      sharp: lv(1),
      clarity: cl(1),
      nr: nr(-2),
      grain: 1,
      shiftR: 2,
      shiftB: -4,
    },
  },
  'Velvia Sunset': {
    filmId: 'velvia',
    author: 'Fujimod',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 2,
      highlight: lv(0),
      shadow: lv(1),
      color: lv(2),
      chrome: 2,
      fxblue: 1,
      sharp: lv(1),
      shiftR: 3,
      shiftB: -2,
    },
  },
  'Portra 400': {
    filmId: 'pro-neg-std',
    author: 'FujiXWeekly',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 3,
      highlight: lv(-2),
      shadow: lv(-1),
      color: lv(1),
      chrome: 1,
      sharp: lv(-1),
      grain: 1,
      halation: 1,
      shiftR: 2,
      shiftB: -4,
    },
  },
  'Nostalgic Neg.': {
    filmId: 'leica-x',
    author: 'Fujimod',
    recipe: {
      ...BASE_RECIPE,
      dr: 2,
      highlight: lv(-1),
      shadow: lv(1),
      color: lv(1),
      chrome: 1,
      grain: 1,
      shiftR: 3,
      shiftB: -3,
    },
  },
  'Night Neutral': {
    filmId: 'pro-neg-hi',
    author: 'Fujimod',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 2,
      highlight: lv(-1),
      shadow: lv(-1),
      color: lv(0),
      nr: nr(-1),
      halation: 1,
      shiftR: 0,
      shiftB: 1,
    },
  },
  'Tri-X 400': {
    filmId: 'acros',
    author: 'FujiXWeekly',
    recipe: {
      ...NEUTRAL_RECIPE,
      dr: 2,
      highlight: lv(1),
      shadow: lv(2),
      sharp: lv(1),
      clarity: cl(2),
      grain: 2,
      grainSize: 1,
      shiftR: 0,
      shiftB: 0,
    },
  },
  'PROVIA/STANDARD': {
    filmId: 'provia',
    author: 'FUJIFILM',
    recipe: { ...NEUTRAL_RECIPE },
  },
  'Velvia/VIVID': {
    filmId: 'velvia',
    author: 'FUJIFILM',
    recipe: { ...NEUTRAL_RECIPE },
  },
  ACROS: {
    filmId: 'acros',
    author: 'FUJIFILM',
    recipe: { ...NEUTRAL_RECIPE, grain: 1 },
  },
};

export interface SampleCardData {
  photos: Photo[];
  groups: PhotoGroup[];
  liveSlots: Record<CustomSlot, string>;
}

export function buildSampleCard(): SampleCardData {
  const photos: Photo[] = [];
  const groups: PhotoGroup[] = [];
  const liveSlots = defaultLiveSlots();

  const mk = (abs: number, sc: SceneKind, overrides?: Partial<Photo>): Photo => {
    const p: Photo = {
      no: 0,
      abs,
      scene: sc,
      x: 40,
      exp: 1,
      person: false,
      film: 'CLASSIC CHROME',
      recipe: 'Kodachrome 64',
      c: 'C3',
      ss: '1/250',
      f: 'F5.6',
      iso: 'ISO 200',
      ev: '±0',
      mode: 'A · MULTI',
      lens: 'XF35mmF1.4 R',
      fl: '35mm',
      drive: 'S',
      type: 'still',
      group: null,
      picked: false,
      rejected: false,
      rating: 0,
      protect: false,
      jpeg: true,
      raw: true,
      erased: false,
      dur: 0,
      ...overrides,
    };
    photos.push(p);
    return p;
  };

  const grp = (
    kind: GroupKind,
    short: string,
    label: string,
    setting: GroupSettingKey,
  ): PhotoGroup => {
    const g: PhotoGroup = { kind, short, label, setting, frames: [], key: null, ungrouped: false };
    groups.push(g);
    return g;
  };

  const at = (day: number, h: number, m: number, s = 0): number =>
    (day * 1440 + h * 60 + m) * 60 + s;

  // Nov 22, snow & mountain ridge (4 items, 8 frames)
  mk(at(22, 14, 2), 'snow', {
    img: 29,
    x: 30,
    recipe: 'Nostalgic Neg.',
    c: 'C1',
    ss: '1/1000',
    f: 'F8',
    iso: 'ISO 200',
    mode: 'A · MULTI',
  });
  const aeb5 = grp('bkt', 'AE BKT', 'AE BKT ±2 EV', 'brackets');
  const aeb5Exp = [0.62, 0.8, 1, 1.12, 1.25] as const;
  const aeb5Ss = ['1/2000', '1/1000', '1/500', '1/250', '1/125'] as const;
  ([-2, -1, 0, 1, 2] as const).forEach((ev, i) =>
    aeb5.frames.push(
      mk(at(22, 14, 10, i), 'snow', {
        img: 166,
        x: 62,
        exp: aeb5Exp[i],
        ev: ev > 0 ? `+${ev}` : ev === 0 ? '±0' : String(ev),
        group: aeb5,
        drive: 'AE BKT',
        ss: aeb5Ss[i],
        f: 'F8',
        mode: 'A · MULTI',
        recipe: 'Nostalgic Neg.',
        c: 'C1',
      }),
    ),
  );
  mk(at(22, 14, 18), 'snow', {
    img: 121,
    x: 44,
    recipe: 'Nostalgic Neg.',
    c: 'C1',
    rating: 4,
    picked: true,
  });
  mk(at(22, 14, 26), 'forest', {
    img: 15,
    ss: '1/30',
    f: 'F11',
    mode: 'S · MULTI',
    recipe: 'Nostalgic Neg.',
    c: 'C1',
  });

  // Nov 26, evening street & bridge (3 items, 3 frames)
  mk(at(26, 17, 40), 'street', { img: 164, x: 70, ss: '1/500', f: 'F4' });
  mk(at(26, 17, 52), 'street', {
    img: 183,
    type: 'movie',
    dur: 42,
    ss: '1/60',
    f: 'F4',
    iso: 'ISO 400',
    film: 'CLASSIC CHROME',
    recipe: 'Kodachrome 64',
    drive: 'MOVIE 4K 30P',
  });
  mk(at(26, 18, 5), 'night', {
    img: 84,
    x: 0,
    ss: '8"',
    f: 'F5.6',
    iso: 'ISO 400',
    mode: 'M · MULTI',
    recipe: 'Night Neutral',
    c: 'C5',
    lens: 'XF16mmF1.4 R WR',
    fl: '16mm',
  });

  // Nov 27, lake & park (4 items, 7 frames)
  mk(at(27, 16, 5), 'forest', {
    img: 177,
    x: 20,
    recipe: 'Nostalgic Neg.',
    c: 'C1',
    ss: '1/125',
    f: 'F4',
    mode: 'A · MULTI',
  });
  mk(at(27, 16, 12), 'sea', {
    img: 74,
    ss: '1/1000',
    f: 'F8',
    lens: 'XF55-200mmF3.5-4.8',
    fl: '135mm',
  });
  const dg = grp('burst', 'BURST', 'BURST · CL 5 fps', 'bursts');
  for (let i = 0; i < 4; i++) {
    dg.frames.push(
      mk(at(27, 16, 20, 10) + Math.floor(i / 2), 'sea', {
        img: `dg${i + 1}`,
        ss: '1/1000',
        f: 'F4',
        iso: 'ISO 400',
        mode: 'S · MULTI',
        group: dg,
        drive: 'CL',
        picked: i === 1,
      }),
    );
  }
  mk(at(27, 16, 28), 'forest', {
    img: 85,
    ss: '1/500',
    f: 'F8',
    recipe: 'Kodachrome 64',
    rating: 3,
  });

  // Today, sunset coast walk (8 items = 2 full rows at 4/row, 38 frames)
  mk(at(28, 18, 12), 'sea', { img: 16, x: 17, ss: '1/1000', f: 'F8', rating: 3 });
  const ot = grp('burst', 'BURST', 'BURST · CL 3 fps', 'bursts');
  for (let i = 0; i < 5; i++) {
    ot.frames.push(
      mk(at(28, 18, 16, i), 'snow', {
        img: `ot${i + 1}`,
        ss: '1/1600',
        f: 'F5.6',
        iso: 'ISO 800',
        mode: 'S · MULTI',
        lens: 'XF100-400mm',
        fl: '280mm',
        group: ot,
        drive: 'CL',
      }),
    );
  }
  const fb = grp('bkt', 'FILM BKT', 'FILM SIM BKT', 'brackets');
  const fbFilms: readonly FilmSim[] = ['PROVIA', 'VELVIA', 'ACROS'];
  fbFilms.forEach((fm, i) =>
    fb.frames.push(
      mk(at(28, 18, 32, i), 'street', {
        img: 49,
        x: 60,
        film: fm,
        recipe: fm === 'PROVIA' ? 'PROVIA/STANDARD' : fm === 'VELVIA' ? 'Velvia/VIVID' : 'ACROS',
        c: '',
        group: fb,
        drive: 'FILM BKT',
        ss: '1/250',
        f: 'F5.6',
        picked: i === 2,
      }),
    ),
  );
  const iv = grp('interval', 'INTERVAL', 'INTERVAL · 30 s', 'interval');
  for (let i = 0; i < 8; i++) {
    iv.frames.push(
      mk(at(28, 18, 35, 0) + i * 30, 'sunset', {
        img: `iv${i + 1}`,
        ss: '1/2000',
        f: 'F11',
        iso: 'ISO 200',
        mode: 'M · SPOT',
        recipe: 'Velvia Sunset',
        c: 'C2',
        lens: 'XF55-200mmF3.5-4.8',
        fl: '200mm',
        group: iv,
        drive: 'INTERVAL',
        picked: i === 4,
      }),
    );
  }
  const ab = grp('bkt', 'AE BKT', 'AE BKT ±1 EV', 'brackets');
  const abExp = [0.75, 1, 1.18] as const;
  const abSs = ['1/2000', '1/1000', '1/500'] as const;
  ([-1, 0, 1] as const).forEach((ev, i) =>
    ab.frames.push(
      mk(at(28, 18, 42, i), 'sunset', {
        img: 110,
        x: 30,
        exp: abExp[i],
        ev: ev > 0 ? '+1' : ev === 0 ? '±0' : '-1',
        group: ab,
        drive: 'AE BKT',
        ss: abSs[i],
        f: 'F4',
        iso: 'ISO 200',
        mode: 'A · MULTI',
      }),
    ),
  );
  const ol = grp('burst', 'BURST', 'BURST · CH 8 fps', 'bursts');
  for (let i = 0; i < 5; i++) {
    ol.frames.push(
      mk(at(28, 18, 46, 3), 'street', {
        img: `ol${i + 1}`,
        ss: '1/1000',
        f: 'F4',
        iso: 'ISO 400',
        mode: 'S · MULTI',
        group: ol,
        drive: 'CH 8 fps',
        picked: i === 2,
      }),
    );
  }
  mk(at(28, 18, 49), 'sunset', {
    img: 64,
    ss: '1/500',
    f: 'F2',
    iso: 'ISO 200',
    mode: 'A · SPOT',
    lens: 'XF56mmF1.2 R',
    fl: '56mm',
    recipe: 'Portra 400',
    c: 'C4',
    rating: 4,
    person: true,
    fp: [0.62, 0.3],
  });
  const ch = grp('burst', 'BURST', 'BURST · CH 11 fps', 'bursts');
  for (let i = 0; i < 12; i++) {
    ch.frames.push(
      mk(at(28, 18, 52, 7) + Math.floor(i / 11), 'forest', {
        img: `pb${pad2(i + 1)}`,
        fp: [0.5, 0.55],
        ss: '1/2000',
        f: 'F5.6',
        iso: 'ISO 800',
        ev: '+1/3',
        group: ch,
        drive: 'CH 11 fps',
        picked: [5, 7, 9].includes(i),
        rating: i === 7 ? 3 : 0,
      }),
    );
  }

  photos.sort((a, b) => a.abs - b.abs);
  photos.forEach((p, i) => {
    p.no = 360 + i;
  });

  return { photos, groups, liveSlots };
}
