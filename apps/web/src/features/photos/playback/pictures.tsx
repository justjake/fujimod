/* Playback's pictures, declared in the kit's terms from the engine's state:
   the facts over the photo in single view. The engine still draws the photo
   and decides what each key does. */
import type { Picture } from '../../../design/kit/terms';
import type { PlaybackEngine } from './engine';
import { dateOf, fno } from './sample-card';
import type { ViewName } from './types';

/** The Picture the engine's view shows, if it shows one. */
export function pictureOver(engine: PlaybackEngine, view: ViewName): Picture | null {
  const st = engine.st;
  const p = st.photo;
  if (view !== 'single' || !p || st.disp !== 0) return null;
  const group = st.inGroup ?? (p.group && engine.gOn(p.group) ? p.group : null);
  const frames = group ? engine.gFrames(group) : [];
  const movie = p.type === 'movie';
  return {
    title: `${fno(p)}${engine.versionTitle(p)}`,
    when: dateOf(p),
    belongs: group
      ? {
          text: st.inGroup
            ? `${group.short} ${frames.indexOf(p) + 1}/${frames.length}`
            : `${group.short} · ${frames.length}`,
          group: true,
        }
      : movie
        ? { text: 'MOV', group: false }
        : undefined,
    rating: p.rating || undefined,
    protected: p.protect,
    mark: p.rejected ? 'reject' : p.picked ? 'pick' : null,
    file: movie ? '4K 30P' : [p.jpeg ? 'F' : '', p.raw ? 'RAW' : ''].filter(Boolean).join('+'),
    exposure: movie ? undefined : [p.ss, p.f, p.iso, p.ev],
    look: movie ? undefined : { recipe: p.recipe, slot: p.c || undefined, size: '3:2 L' },
  };
}
