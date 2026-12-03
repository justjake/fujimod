import type { Photo, SceneKind } from './types';

export const ICONS = {
  stack: (c = '#fff', s = 20): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 20 20" fill="none" stroke="${c}" stroke-width="1.7" aria-hidden="true"><rect x="2" y="6" width="12" height="11" rx="1"/><path d="M5 3.5h11.5v11"/></svg>`,
  check: (c = '#fff', s = 12): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 14 14" fill="none" stroke="${c}" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.8 7.3l2.9 2.9 5.6-6.2"/></svg>`,
  x: (s = 11): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 12 12" fill="none" stroke="#fff" stroke-width="2.1" stroke-linecap="round" aria-hidden="true"><path d="M3 3l6 6M9 3l-6 6"/></svg>`,
  star: (fill: boolean, s = 18): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 20 20" aria-hidden="true"><path d="M10 1.8l2.5 5.3 5.7.7-4.2 3.9 1.1 5.7L10 14.6l-5.1 2.8 1.1-5.7L1.8 7.8l5.7-.7z" ${fill ? 'fill="#fff"' : 'fill="none" stroke="#999" stroke-width="1.3"'}/></svg>`,
  key: (s = 14): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 14 14" aria-hidden="true"><path d="M3 1.5h8v11L7 9.5l-4 3z" fill="#fff"/></svg>`,
  lock: (s = 18): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 20 20" fill="none" stroke="#fff" stroke-width="1.8" aria-hidden="true"><rect x="4" y="9" width="12" height="9" rx="1"/><path d="M7 9V6a3 3 0 0 1 6 0v3"/></svg>`,
  chev: '<svg width="12" height="20" viewBox="0 0 12 20" fill="none" stroke="#bbb" stroke-width="2" aria-hidden="true"><path d="M3 4l6 6-6 6"/></svg>',
  play: (s = 34): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 28 28" aria-hidden="true"><path d="M9 5l15 9-15 9z" fill="#fff"/></svg>`,
  pause: (s = 34): string =>
    `<svg width="${s}" height="${s}" viewBox="0 0 28 28" aria-hidden="true"><path d="M8 5h4v18H8zM16 5h4v18h-4z" fill="#fff"/></svg>`,
  zoom: '<svg width="20" height="20" viewBox="0 0 20 20" fill="none" stroke="#fff" stroke-width="1.8" aria-hidden="true"><circle cx="8.5" cy="8.5" r="6"/><path d="M13 13l5 5M6 8.5h5M8.5 6v5"/></svg>',
} as const;

export const LIBRARY_TABS: readonly { readonly name: string; readonly svg: string }[] = [
  {
    name: 'ALL',
    svg: '<svg width="28" height="28" viewBox="0 0 28 28" fill="none" stroke="currentColor" stroke-width="2.2"><rect x="3" y="3" width="9" height="9"/><rect x="16" y="3" width="9" height="9"/><rect x="3" y="16" width="9" height="9"/><rect x="16" y="16" width="9" height="9"/></svg>',
  },
  {
    name: 'PICKS',
    svg: '<svg width="28" height="28" viewBox="0 0 28 28" fill="none" stroke="currentColor" stroke-width="2.2"><circle cx="14" cy="14" r="11"/><path d="M8.5 14.5l4 4 7-8"/></svg>',
  },
  {
    name: 'DAYS',
    svg: '<svg width="28" height="28" viewBox="0 0 28 28" fill="none" stroke="currentColor" stroke-width="2.2"><rect x="3" y="6" width="22" height="19" rx="1"/><path d="M3 12h22M9 3v6M19 3v6"/></svg>',
  },
  {
    name: 'MENU',
    svg: '<svg width="28" height="28" viewBox="0 0 28 28" fill="currentColor" aria-hidden="true"><path transform="translate(26 2) scale(-1 1)" d="M22.7 19l-9.1-9.1c.9-2.3.4-5-1.5-6.9-2-2-5-2.4-7.4-1.3L9 6 6 9 1.6 4.7C.4 7.1.9 10.1 2.9 12.1c1.9 1.9 4.6 2.4 6.9 1.5l9.1 9.1c.4.4 1 .4 1.4 0l2.3-2.3c.5-.4.5-1.1.1-1.4z"/></svg>',
  },
];

const FALLBACK_SCENES: Record<SceneKind, (p: Photo) => string> = {
  sunset: (p) =>
    `<div style="inset:0;background:linear-gradient(180deg,#f7c98a 0%,#f0a25e 30%,#d9774a 46%,#8a4a36 56%,#3b2a22 57%,#231b16 100%)"></div>
    <div style="left:56%;top:37%;width:21%;height:31%;border-radius:50%;background:radial-gradient(circle,#fff6d6 0%,#ffd685 30%,rgba(255,190,110,0) 70%)"></div>
    <div style="left:-22%;top:55%;width:86%;height:67%;border-radius:50%;background:#34271f"></div>
    <div style="left:44%;top:57%;width:89%;height:67%;border-radius:50%;background:#2a201a"></div>
    ${
      p.person
        ? `<div style="left:${p.x}%;top:31%;width:6.4%;height:10.8%;border-radius:50%;background:#1a1411;box-shadow:0 0 6px rgba(255,214,140,.8)"></div>
    <div style="left:${p.x - 3.9}%;top:42.5%;width:14.4%;height:40%;border-radius:40% 40% 8% 8%;background:#1a1411;box-shadow:0 0 8px rgba(255,214,140,.55)"></div>`
        : ''
    }`,
  sea: (p) =>
    `<div style="inset:0;background:linear-gradient(180deg,#a9c8de 0%,#dfe7ec 46%,#3c6c89 52%,#1d3c52 100%)"></div>
    <div style="left:${p.x}%;top:42%;width:8%;height:7%;border-radius:2px 2px 30% 30%;background:#f2f2f2"></div>
    <div style="left:${p.x + 3.6}%;top:28%;width:.6%;height:14%;background:#3a3a3a"></div>`,
  street: (p) =>
    `<div style="inset:0;background:linear-gradient(110deg,#cfc7bb 0%,#8b8378 45%,#3a3937 70%,#b8442f 71%,#6d281e 100%)"></div>
    <div style="left:12%;top:30%;width:22%;height:70%;background:#4a4642"></div>
    <div style="left:37%;top:22%;width:17%;height:78%;background:#5c5751"></div>
    <div style="left:${p.x}%;top:58%;width:3%;height:5%;border-radius:50%;background:#1b1b1b"></div>
    <div style="left:${p.x - 0.8}%;top:63%;width:4.6%;height:20%;border-radius:30% 30% 4% 4%;background:#1b1b1b"></div>`,
  cafe: (p) =>
    `<div style="inset:0;background:radial-gradient(circle at 45% 45%,#e2b48d 0 16%,#6a5246 17%,#2f2925 100%)"></div>
    <div style="left:${p.x}%;top:52%;width:20%;height:10%;border-radius:50%;background:#f4efe8;box-shadow:0 6px 0 #d8cfc3"></div>
    <div style="left:${p.x + 6}%;top:50%;width:8%;height:6%;border-radius:50%;background:#3b2417"></div>`,
  forest: (p) =>
    `<div style="inset:0;background:linear-gradient(160deg,#7f9d5a 0%,#4f6e3c 40%,#34512d 65%,#1a2917 100%)"></div>
    <div style="left:${p.x + 10}%;top:12%;width:4%;height:88%;background:#2a1f16"></div>
    <div style="left:${p.x}%;top:4%;width:28%;height:34%;border-radius:50%;background:#3f5f2f"></div>`,
  night: (p) =>
    `<div style="inset:0;background:radial-gradient(ellipse at 60% 30%,#2f4374 0%,#0e1630 55%,#05070e 100%)"></div>
    <div style="inset:0;transform:rotate(${p.x * 1.5}deg) scale(1.4);background-image:radial-gradient(circle at 12% 20%,#fff 0 1px,transparent 2px),radial-gradient(circle at 30% 12%,#fff 0 1.2px,transparent 2px),radial-gradient(circle at 46% 30%,#fff 0 1px,transparent 2px),radial-gradient(circle at 62% 16%,#fff 0 1.4px,transparent 2px),radial-gradient(circle at 76% 34%,#fff 0 1px,transparent 2px),radial-gradient(circle at 88% 10%,#fff 0 1.2px,transparent 2px),radial-gradient(circle at 22% 42%,#fff 0 1px,transparent 2px),radial-gradient(circle at 54% 8%,#fff 0 1px,transparent 2px),radial-gradient(circle at 70% 46%,#fff 0 1px,transparent 2px)"></div>
    <div style="left:0;top:62%;width:100%;height:38%;background:#05060a;clip-path:polygon(0 60%,18% 20%,34% 55%,52% 10%,70% 50%,86% 25%,100% 45%,100% 100%,0 100%)"></div>`,
  snow: (p) =>
    `<div style="inset:0;background:linear-gradient(180deg,#b9cbe0 0%,#dfe7ef 55%,#eef2f6 100%)"></div>
    <div style="left:0;top:28%;width:100%;height:50%;background:#7d8b9a;clip-path:polygon(0 100%,22% 30%,36% 55%,58% 0,80% 48%,100% 22%,100% 100%)"></div>
    <div style="left:0;top:28%;width:100%;height:50%;background:#f4f7fa;clip-path:polygon(17% 44%,22% 30%,27% 40%,53% 12%,58% 0,64% 15%,96% 28%,100% 22%,100% 34%)"></div>
    <div style="left:${p.x}%;top:70%;width:3%;height:9%;background:#2b3440;border-radius:30% 30% 4% 4%"></div>`,
};

function photoFilter(p: Photo): string {
  let f = `brightness(${p.exp})`;
  if (p.film === 'ACROS') f += ' grayscale(1) contrast(1.15)';
  if (p.film === 'VELVIA') f += ' saturate(1.4) contrast(1.05)';
  return f;
}

export function sceneHtml(p: Photo, style: string): string {
  if (p.developedUrl) {
    return `<div class="scene" style="${style}"><img src="${p.developedUrl}" alt="" draggable="false" decoding="sync" style="position:absolute;inset:0;width:100%;height:100%;object-fit:cover;display:block"></div>`;
  }
  if (p.img !== undefined) {
    const dx = p.dx ?? 0;
    const dy = p.dy ?? 0;
    const m = Math.max(Math.abs(dx), Math.abs(dy)) ? 1 + Math.max(Math.abs(dx), Math.abs(dy)) : 0;
    return `<div class="scene" style="${style};filter:${photoFilter(p)}"><img src="/features/playback/img/${p.img}.webp" alt="" draggable="false" decoding="sync" style="position:absolute;left:${dx - m}%;top:${dy - m}%;width:${100 + 2 * m}%;height:${100 + 2 * m}%;object-fit:cover;display:block"></div>`;
  }
  return `<div class="scene" style="${style};filter:${photoFilter(p)}">${FALLBACK_SCENES[p.scene](p)}</div>`;
}

type Peak = readonly [number, number, number];
interface HistProfile {
  readonly r: readonly Peak[];
  readonly g: readonly Peak[];
  readonly b: readonly Peak[];
}

const HIST_PROFILES: Record<SceneKind, HistProfile> = {
  sunset: {
    r: [
      [0.24, 0.11, 0.55],
      [0.64, 0.14, 0.78],
      [0.89, 0.08, 0.88],
    ],
    g: [
      [0.22, 0.11, 0.52],
      [0.56, 0.14, 0.68],
      [0.84, 0.09, 0.62],
    ],
    b: [
      [0.18, 0.1, 0.62],
      [0.42, 0.13, 0.44],
      [0.76, 0.09, 0.34],
    ],
  },
  snow: {
    r: [
      [0.18, 0.09, 0.36],
      [0.52, 0.14, 0.52],
      [0.82, 0.1, 0.86],
    ],
    g: [
      [0.19, 0.09, 0.38],
      [0.54, 0.14, 0.56],
      [0.84, 0.1, 0.88],
    ],
    b: [
      [0.22, 0.1, 0.44],
      [0.58, 0.14, 0.62],
      [0.87, 0.1, 0.92],
    ],
  },
  night: {
    r: [
      [0.08, 0.06, 0.92],
      [0.22, 0.1, 0.48],
      [0.72, 0.08, 0.18],
    ],
    g: [
      [0.07, 0.06, 0.88],
      [0.2, 0.09, 0.42],
      [0.68, 0.08, 0.14],
    ],
    b: [
      [0.09, 0.07, 0.94],
      [0.26, 0.11, 0.54],
      [0.62, 0.08, 0.12],
    ],
  },
  sea: {
    r: [
      [0.28, 0.12, 0.48],
      [0.6, 0.13, 0.62],
      [0.82, 0.08, 0.45],
    ],
    g: [
      [0.3, 0.12, 0.58],
      [0.64, 0.13, 0.72],
      [0.84, 0.08, 0.52],
    ],
    b: [
      [0.34, 0.12, 0.66],
      [0.7, 0.14, 0.82],
      [0.88, 0.08, 0.64],
    ],
  },
  street: {
    r: [
      [0.22, 0.11, 0.64],
      [0.52, 0.15, 0.68],
      [0.88, 0.07, 0.66],
    ],
    g: [
      [0.21, 0.11, 0.6],
      [0.5, 0.15, 0.66],
      [0.87, 0.07, 0.64],
    ],
    b: [
      [0.2, 0.11, 0.56],
      [0.48, 0.14, 0.6],
      [0.86, 0.07, 0.62],
    ],
  },
  forest: {
    r: [
      [0.18, 0.1, 0.62],
      [0.46, 0.14, 0.68],
      [0.84, 0.09, 0.56],
    ],
    g: [
      [0.22, 0.11, 0.72],
      [0.52, 0.14, 0.78],
      [0.84, 0.09, 0.58],
    ],
    b: [
      [0.16, 0.09, 0.54],
      [0.42, 0.13, 0.48],
      [0.82, 0.09, 0.5],
    ],
  },
  cafe: {
    r: [
      [0.25, 0.12, 0.6],
      [0.65, 0.14, 0.7],
    ],
    g: [
      [0.25, 0.12, 0.62],
      [0.62, 0.14, 0.68],
    ],
    b: [
      [0.25, 0.12, 0.58],
      [0.6, 0.14, 0.62],
    ],
  },
};

interface HistData {
  readonly mono: boolean;
  readonly rB: number[];
  readonly gB: number[];
  readonly bB: number[];
  readonly yB: number[];
  readonly clipR: boolean;
  readonly clipG: boolean;
  readonly clipB: boolean;
}

function computeHistData(p: Photo): HistData {
  const N = 96;
  const shift = Math.round((p.exp - 1) * 28);
  const hash = (s: number, i: number) => {
    const x = Math.sin((s * 127.1 + i * 311.7) * 0.13) * 43758.5453;
    return x - Math.floor(x);
  };
  const gauss = (x: number, mu: number, sig: number, a: number) =>
    a * Math.exp(-((x - mu) * (x - mu)) / (2 * sig * sig));
  const prof = HIST_PROFILES[p.scene];
  const mkBins = (peaks: readonly Peak[], seed: number): number[] => {
    const raw = Array.from({ length: N }, () => 0);
    for (let i = 0; i < N; i++) {
      const t = i / (N - 1);
      let v = 0.03;
      for (const [mu, sig, a] of peaks) v += gauss(t, mu, sig, a);
      const jag =
        0.76 +
        0.42 * hash(seed, i) +
        (hash(seed + 19, i) > 0.82 ? 0.18 : 0) -
        (hash(seed + 37, i) > 0.85 ? 0.14 : 0);
      raw[i] = Math.max(0.01, v * jag);
    }
    const out = Array.from({ length: N }, () => 0);
    for (let i = 0; i < N; i++) {
      const j = Math.max(0, Math.min(N - 1, i + shift));
      out[j] += raw[i];
    }
    if (shift > 0) out[N - 1] = Math.min(1.45, out[N - 1] * 0.55);
    if (shift < 0) out[0] = Math.min(1.45, out[0] * 0.55);
    const mx = Math.max(1, ...out);
    return out.map((v) => Math.min(1, v / mx));
  };
  const mono = p.film === 'ACROS';
  const rB = mkBins(prof.r, p.no * 3 + 1);
  const gB = mono ? rB : mkBins(prof.g, p.no * 3 + 2);
  const bB = mono ? rB : mkBins(prof.b, p.no * 3 + 3);
  const yB = rB.map((_, i) => Math.min(1, 0.3 * rB[i] + 0.59 * gB[i] + 0.11 * bB[i]));
  const clipR = rB[N - 1] > 0.72 || p.exp > 1.05 || (p.scene === 'sunset' && p.exp >= 1);
  const clipG = gB[N - 1] > 0.72 || p.exp > 1.05;
  const clipB = bB[N - 1] > 0.72 || p.exp > 1.15;
  return { mono, rB, gB, bB, yB, clipR, clipG, clipB };
}

function histPath(bins: number[], fill: boolean): string {
  const N = bins.length;
  const pts = bins.map(
    (v, i) => `${((i / (N - 1)) * 330).toFixed(1)} ${(104 - v * 96).toFixed(1)}`,
  );
  return fill ? `M0 104 L${pts.join(' L')} L330 104 Z` : `M${pts.join(' L')}`;
}

export function histSvg(p: Photo, rw: number, hh: number): string {
  const { mono, rB, gB, bB, yB, clipR, clipG, clipB } = computeHistData(p);
  const clipDots =
    clipR || clipG || clipB
      ? `<div style="position:absolute;right:6px;top:5px;display:flex;align-items:center;gap:4px;font-size:11px;letter-spacing:.6px;color:#ccc">${clipR ? '<span style="width:7px;height:7px;border-radius:50%;background:#ff554a"></span>' : ''}${clipG ? '<span style="width:7px;height:7px;border-radius:50%;background:#52d162"></span>' : ''}${clipB ? '<span style="width:7px;height:7px;border-radius:50%;background:#5c94ff"></span>' : ''}<span>CLIP</span></div>`
      : '';
  return `<div class="histbox" style="position:relative;width:${rw}px;height:${hh}px;box-sizing:border-box"><svg width="${rw}" height="${hh}" viewBox="0 0 330 104" preserveAspectRatio="none" role="img" aria-label="RGB histogram">
    <rect width="330" height="104" fill="#111"/>
    <path d="M82 0V104M165 0V104M247 0V104" stroke="#262626"/>
    ${
      mono
        ? `<path d="${histPath(yB, true)}" fill="#cfcfcf" fill-opacity=".42"/><path d="${histPath(yB, false)}" fill="none" stroke="#fff" stroke-width="1.3"/>`
        : `<path d="${histPath(rB, true)}" fill="#e0453a" fill-opacity=".5"/><path d="${histPath(gB, true)}" fill="#4cc25a" fill-opacity=".46"/><path d="${histPath(bB, true)}" fill="#4a7fe0" fill-opacity=".48"/><path d="${histPath(yB, false)}" fill="none" stroke="#fff" stroke-width="1.25" stroke-opacity=".92"/>`
    }
  </svg>${clipDots}</div>`;
}

/** Stacked individual Y / R / G / B histogram lanes for the expanded histogram overlay. */
export function histChannelsSvg(p: Photo, rw: number, laneH: number): string {
  const { mono, rB, gB, bB, yB, clipR, clipG, clipB } = computeHistData(p);
  if (mono) return histSvg(p, rw, laneH * 2 + 10);
  const lanes: readonly {
    label: string;
    bins: number[];
    fill: string;
    stroke: string;
    clip: boolean;
  }[] = [
    { label: 'Y', bins: yB, fill: '#d8d8d8', stroke: '#ffffff', clip: clipR && clipG && clipB },
    { label: 'R', bins: rB, fill: '#e0453a', stroke: '#ff6b61', clip: clipR },
    { label: 'G', bins: gB, fill: '#4cc25a', stroke: '#6ee07c', clip: clipG },
    { label: 'B', bins: bB, fill: '#4a7fe0', stroke: '#78aaff', clip: clipB },
  ];
  return `<div class="hist-lanes" style="display:flex;flex-direction:column;gap:4px">${lanes
    .map(
      (
        ch,
      ) => `<div class="histbox" style="position:relative;width:${rw}px;height:${laneH}px;box-sizing:border-box">
        <svg width="${rw}" height="${laneH}" viewBox="0 0 330 104" preserveAspectRatio="none" role="img" aria-label="${ch.label} channel histogram">
          <rect width="330" height="104" fill="#111"/>
          <path d="M82 0V104M165 0V104M247 0V104" stroke="rgba(255,255,255,.12)"/>
          <path d="${histPath(ch.bins, true)}" fill="${ch.fill}" fill-opacity=".48"/>
          <path d="${histPath(ch.bins, false)}" fill="none" stroke="${ch.stroke}" stroke-width="1.6" stroke-opacity=".95"/>
        </svg>
        <span class="hist-ch-tag" style="color:${ch.stroke}">${ch.label}</span>
        ${ch.clip ? `<span class="hist-ch-clip k-round" style="background:${ch.stroke}"></span>` : ''}
      </div>`,
    )
    .join('')}</div>`;
}
