/* The library as the Collection shows it: its places, sorting, the tiles
   it shows and what its bar does to the chosen frames. Read from the
   playback engine's photos and sessions; the actions change those photos
   and the engine redraws. */
import { dayLabel, dayOf, sessionHead } from '../sample-card';
import type { Photo, PhotoGroup, Session } from '../types';

/** What the Collection reads from the library. */
export interface Library {
  M: Session[];
  live(): Photo[];
  gOn(g: PhotoGroup): boolean;
  keyOf(g: PhotoGroup): Photo;
}

export type Place =
  | { kind: 'all' }
  | { kind: 'picks' }
  | { kind: 'recent' }
  | { kind: 'rejects' }
  | { kind: 'day'; day: number }
  | { kind: 'folder'; folder: number };

export type SortOrder = 'newest' | 'oldest' | 'number' | 'rating';

export const SORT_ORDERS: readonly { v: SortOrder; label: string }[] = [
  { v: 'newest', label: 'NEWEST' },
  { v: 'oldest', label: 'OLDEST' },
  { v: 'number', label: 'FILE NO.' },
  { v: 'rating', label: 'RATING' },
];

/** One thumbnail: a frame, a stack of a group's frames, or a saved version. */
export interface Tile {
  key: string;
  /** The frame it shows: the stack's key frame. */
  photo: Photo;
  /** The frames its actions change. */
  frames: Photo[];
  stack: PhotoGroup | null;
  /** In RECENT EDITS, the version it shows. */
  version?: number;
}

/** A run of tiles under a header: a session, or a rating. */
export interface Band {
  head: string | null;
  tiles: Tile[];
}

export const folderOf = (p: Photo): number => p.folder ?? 100;
export const folderName = (folder: number): string => `${folder}_FUJI`;

const photoTile = (p: Photo): Tile => ({ key: `p:${p.no}`, photo: p, frames: [p], stack: null });

/** Every folder with its count, the ones made but still empty included. */
export function folders(
  lib: Library,
  made: readonly number[],
): { folder: number; count: number }[] {
  const counts = new Map<number, number>(made.map((f) => [f, 0]));
  for (const p of lib.live()) counts.set(folderOf(p), (counts.get(folderOf(p)) ?? 0) + 1);
  if (counts.size === 0) counts.set(100, 0);
  return [...counts].sort((a, b) => a[0] - b[0]).map(([folder, count]) => ({ folder, count }));
}

/** The folder NEW FOLDER makes: the one after the highest. */
export const nextFolder = (lib: Library, made: readonly number[]): number =>
  Math.min(999, Math.max(...folders(lib, made).map((f) => f.folder)) + 1);

/** The saved versions across every frame, the latest edit first. */
export function recentEdits(lib: Library): Tile[] {
  /* A JPEG an edit wrote carries its shot's versions: they are listed once,
     on the shot. */
  const edits = lib
    .live()
    .filter((p) => p.sourcePhotoNo === undefined)
    .flatMap((p) => (p.versions ?? []).flatMap((v, i) => (i > 0 ? [{ p, v, i }] : [])));
  edits.sort((a, b) => (b.v.editedAt ?? 0) - (a.v.editedAt ?? 0) || b.p.abs - a.p.abs);
  return edits.map(({ p, i }) => ({
    key: `v:${p.no}:${i}`,
    photo: p,
    frames: [p],
    stack: null,
    version: i,
  }));
}

const inPlace = (place: Place) => (p: Photo) => {
  if (place.kind === 'picks') return p.picked;
  if (place.kind === 'rejects') return p.rejected;
  if (place.kind === 'folder') return folderOf(p) === place.folder;
  if (place.kind === 'day') return dayOf(p.abs) === place.day;
  return true;
};

/** Whether a place stacks a group's frames: not where frames are chosen
 * one by one. */
const stacks = (place: Place) => place.kind !== 'picks' && place.kind !== 'rejects';

/** A session's tiles in a place: a group the library stacks shows as one
 * stack of its frames there. */
function sessionTiles(lib: Library, s: Session, place: Place, flat: boolean): Tile[] {
  const keep = inPlace(place);
  const tiles: Tile[] = [];
  const stacked = new Set<PhotoGroup>();
  for (const p of s.photos) {
    if (!keep(p)) continue;
    const g = !flat && stacks(place) && p.group && lib.gOn(p.group) ? p.group : null;
    if (!g) {
      tiles.push(photoTile(p));
      continue;
    }
    if (stacked.has(g)) continue;
    stacked.add(g);
    const frames = g.frames.filter((f) => !f.erased && keep(f));
    const key = lib.keyOf(g);
    const photo = frames.includes(key) ? key : frames[0];
    tiles.push({ key: `g:${g.frames[0].no}`, photo, frames, stack: g });
  }
  return tiles;
}

const RATING_HEADS = ['NO RATING', '★', '★★', '★★★', '★★★★', '★★★★★'];

/** The place's tiles in the order chosen, under their headers; `flat`
 * shows a group's frames one by one. */
export function collection(lib: Library, place: Place, order: SortOrder, flat = false): Band[] {
  if (place.kind === 'recent') return [{ head: null, tiles: recentEdits(lib) }];
  const sessions = lib.M.map((s) => ({ s, tiles: sessionTiles(lib, s, place, flat) })).filter(
    (b) => b.tiles.length > 0,
  );
  if (order === 'oldest') return sessions.map(({ s, tiles }) => ({ head: sessionHead(s), tiles }));
  if (order === 'newest')
    return sessions
      .reverse()
      .map(({ s, tiles }) => ({ head: sessionHead(s), tiles: [...tiles].reverse() }));
  const all = sessions.flatMap((b) => b.tiles);
  if (order === 'number')
    return [{ head: null, tiles: all.sort((a, b) => a.photo.no - b.photo.no) }];
  /* By rating, frame by frame: a burst's frames can be rated apart. */
  const frames = all.flatMap((t) => (t.stack ? t.frames.map(photoTile) : [t]));
  return [5, 4, 3, 2, 1, 0]
    .map((r) => ({
      head: RATING_HEADS[r],
      tiles: frames.filter((t) => t.photo.rating === r).sort((a, b) => b.photo.abs - a.photo.abs),
    }))
    .filter((b) => b.tiles.length > 0);
}

/** How many frames a place holds. */
export function placeCount(lib: Library, place: Place): number {
  if (place.kind === 'recent') return recentEdits(lib).length;
  return lib.live().filter(inPlace(place)).length;
}

export function placeLabel(place: Place): string {
  if (place.kind === 'all') return 'ALL';
  if (place.kind === 'picks') return 'PICKS';
  if (place.kind === 'recent') return 'RECENT EDITS';
  if (place.kind === 'rejects') return 'REJECTS';
  if (place.kind === 'day') return dayLabel(place.day);
  return folderName(place.folder);
}

export const samePlace = (a: Place, b: Place): boolean => JSON.stringify(a) === JSON.stringify(b);

/** The days that have frames, each with its frames, oldest first. */
export function days(lib: Library): { day: number; photos: Photo[] }[] {
  const by = new Map<number, Photo[]>();
  for (const p of lib.live()) {
    const d = dayOf(p.abs);
    by.set(d, [...(by.get(d) ?? []), p]);
  }
  return [...by].sort((a, b) => a[0] - b[0]).map(([day, photos]) => ({ day, photos }));
}

/* ---------- selection ---------- */

/** A click: Shift extends from the anchor to the tile, Command or Ctrl (or
 * SELECT by touch) adds or removes it, a plain click chooses it alone. */
export function select(
  tiles: readonly Tile[],
  chosen: ReadonlySet<string>,
  anchor: string | null,
  key: string,
  how: 'one' | 'toggle' | 'range',
): Set<string> {
  if (how === 'toggle') {
    const next = new Set(chosen);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    return next;
  }
  if (how === 'range' && anchor) {
    const a = tiles.findIndex((t) => t.key === anchor);
    const b = tiles.findIndex((t) => t.key === key);
    if (a >= 0 && b >= 0) {
      const next = new Set(chosen);
      for (let i = Math.min(a, b); i <= Math.max(a, b); i++) next.add(tiles[i].key);
      return next;
    }
  }
  return new Set([key]);
}

/** The frames the chosen tiles stand for, each once. */
export function chosenFrames(tiles: readonly Tile[], chosen: ReadonlySet<string>): Photo[] {
  const out = new Set<Photo>();
  for (const t of tiles) if (chosen.has(t.key)) for (const f of t.frames) out.add(f);
  return [...out];
}

/** How the bar names what it acts on. */
export const chosenLabel = (n: number): string => (n === 1 ? '1 FRAME' : `${n} FRAMES`);

/* ---------- actions ---------- */

/** PICK, or clears the pick when every frame has one. */
export function pick(frames: readonly Photo[]): void {
  const on = !frames.every((p) => p.picked);
  for (const p of frames) {
    p.picked = on;
    if (on) p.rejected = false;
  }
}

/** REJECT, or clears it when every frame is rejected. */
export function reject(frames: readonly Photo[]): void {
  const on = !frames.every((p) => p.rejected);
  for (const p of frames) {
    p.rejected = on;
    if (on) p.picked = false;
  }
}

export function rate(frames: readonly Photo[], rating: number): void {
  for (const p of frames) p.rating = rating;
}

/** PROTECT, or clears it when every frame is protected. */
export function protect(frames: readonly Photo[]): void {
  const on = !frames.every((p) => p.protect);
  for (const p of frames) p.protect = on;
}

/** MOVE TO FOLDER: each frame's files take the folder's number; its
 * versions go with it. */
export function moveTo(frames: readonly Photo[], folder: number): void {
  for (const p of frames) p.folder = folder;
}

/** ERASE: protected frames stay. Returns how many were erased and kept. */
export function erase(frames: readonly Photo[]): { erased: number; kept: number } {
  let erased = 0;
  for (const p of frames) {
    if (p.protect) continue;
    p.erased = true;
    erased++;
  }
  return { erased, kept: frames.length - erased };
}
