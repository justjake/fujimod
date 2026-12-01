/* The Collection pane of a larger display: the SD card's photos at desk
   size, beside the camera's screens. Places and folders at the side, a sort
   over the grid, and a selection the bar acts on. A click on a frame shows
   it in the camera screen beside. */
import { For, Show, createMemo, createSignal } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { PhotoMark } from '../../../design/kit/pieces';
import { QuestionView } from '../../../design/kit/question';
import type { Question } from '../../../design/kit/terms';
import { ICONS, LIBRARY_TABS } from '../playback/icons';
import { fmtDur, fno, folderName, sessionHead } from '../playback/sample-card';
import type { Playback } from '../playback/screen';
import type { Folder, Photo } from '../playback/types';
import './collection.css';

type Place =
  | { kind: 'all' }
  | { kind: 'picks' }
  | { kind: 'edits' }
  | { kind: 'folder'; no: number };

type Sort = 'newest' | 'oldest' | 'number' | 'rating';

const SORTS: readonly (readonly [Sort, string])[] = [
  ['newest', 'NEWEST FIRST'],
  ['oldest', 'OLDEST FIRST'],
  ['number', 'FILE NUMBER'],
  ['rating', 'RATING'],
];

/** A frame in the grid; in RECENT EDITS, one of its versions. */
interface Tile {
  photo: Photo;
  version?: number;
}

interface Section {
  head?: string;
  tiles: Tile[];
}

const frames = (n: number) => (n === 1 ? '1 FRAME' : `${n} FRAMES`);
/** In a message: 1 frame, 3 frames. */
const some = (n: number) => (n === 1 ? '1 frame' : `${n} frames`);

export function collectionPane(playback: Playback): JSX.Element {
  const engine = playback.engine;
  const rev = playback.revision;
  const [place, setPlace] = createSignal<Place>({ kind: 'all' });
  const [sort, setSort] = createSignal<Sort>('newest');
  const [chosen, setChosen] = createSignal<ReadonlySet<Photo>>(new Set());
  const [anchor, setAnchor] = createSignal<Photo | null>(null);
  const [selecting, setSelecting] = createSignal(false);
  const [moving, setMoving] = createSignal(false);
  const [asking, setAsking] = createSignal<{ question: Question; focus: number } | null>(null);

  const live = () => {
    rev();
    return engine.live();
  };
  const folders = (): readonly Folder[] => {
    rev();
    return engine.folders;
  };
  const recent = () => engine.versions?.recent(live()) ?? [];
  const inPlace = (p: Place): Photo[] => {
    const ps = live();
    if (p.kind === 'picks') return ps.filter((f) => f.picked);
    if (p.kind === 'folder') return ps.filter((f) => f.folder === p.no);
    return ps;
  };
  const placeName = (p: Place) =>
    p.kind === 'all'
      ? 'ALL'
      : p.kind === 'picks'
        ? 'PICKS'
        : p.kind === 'edits'
          ? 'RECENT EDITS'
          : folderName(folders().find((f) => f.no === p.no) ?? { no: p.no, name: '_FUJI' });
  const count = (p: Place) => (p.kind === 'edits' ? recent().length : inPlace(p).length);
  const samePlace = (a: Place, b: Place) =>
    a.kind === b.kind && (a.kind !== 'folder' || (b.kind === 'folder' && a.no === b.no));

  /* One tile per frame and version, kept across redraws. */
  const tiles = new WeakMap<Photo, Map<number, Tile>>();
  const tileOf = (photo: Photo, version?: number): Tile => {
    let byVersion = tiles.get(photo);
    if (!byVersion) tiles.set(photo, (byVersion = new Map()));
    const at = version ?? -1;
    let tile = byVersion.get(at);
    if (!tile) byVersion.set(at, (tile = { photo, version }));
    return tile;
  };

  const sections = createMemo((): Section[] => {
    const p = place();
    if (p.kind === 'edits')
      return [{ tiles: recent().map(({ photo, index }) => tileOf(photo, index)) }];
    const ps = [...inPlace(p)];
    const s = sort();
    if (s === 'number') {
      ps.sort((a, b) => a.folder - b.folder || a.no - b.no);
      return folders()
        .map((f) => ({
          head: folderName(f),
          tiles: ps.filter((x) => x.folder === f.no).map((photo) => tileOf(photo)),
        }))
        .filter((sec) => sec.tiles.length);
    }
    if (s === 'rating') {
      ps.sort((a, b) => b.rating - a.rating || b.abs - a.abs);
      return [5, 4, 3, 2, 1, 0]
        .map((r) => ({
          head: r ? `${'★'.repeat(r)}` : 'NOT RATED',
          tiles: ps.filter((x) => x.rating === r).map((photo) => tileOf(photo)),
        }))
        .filter((sec) => sec.tiles.length);
    }
    ps.sort((a, b) => (s === 'newest' ? b.abs - a.abs : a.abs - b.abs));
    /* By date, frames keep their sessions. */
    const out: Section[] = [];
    let run: Photo[] = [];
    const close = () => {
      if (!run.length) return;
      const start = Math.min(...run.map((x) => x.abs));
      const end = Math.max(...run.map((x) => x.abs));
      out.push({
        head: sessionHead({ items: [], photos: run, start, end, count: run.length }),
        tiles: run.map((photo) => tileOf(photo)),
      });
      run = [];
    };
    for (const x of ps) {
      const last = run.at(-1);
      if (last && Math.abs(x.abs - last.abs) > engine.S.gap * 60) close();
      run.push(x);
    }
    close();
    return out;
  });
  /* The grid's entries: each section's head, then its tiles. Heads are kept
     across redraws as tiles are. */
  const heads = new Map<string, { head: string }>();
  const headOf = (head: string) => {
    let entry = heads.get(head);
    if (!entry) heads.set(head, (entry = { head }));
    return entry;
  };
  const entries = () =>
    sections().flatMap((sec): (Tile | { head: string })[] =>
      sec.head ? [headOf(sec.head), ...sec.tiles] : sec.tiles,
    );
  const order = () => sections().flatMap((sec) => sec.tiles.map((t) => t.photo));

  const selection = () => {
    rev();
    return [...chosen()].filter((p) => !p.erased);
  };
  const isChosen = (p: Photo) => chosen().has(p);
  const shown = (t: Tile) => {
    rev();
    const st = engine.st;
    return (
      st.photo === t.photo &&
      st.view === 'single' &&
      (t.version === undefined || engine.shownVersionOf(t.photo) === t.version)
    );
  };

  const show = (t: Tile) => {
    engine.showPhoto(t.photo);
    if (t.version !== undefined) engine.showVersion(t.photo, t.version);
  };
  const choose = (t: Tile, event: MouseEvent) => {
    const p = t.photo;
    const from = anchor();
    if (event.shiftKey && from) {
      const list = order();
      const a = list.indexOf(from);
      const b = list.indexOf(p);
      if (a >= 0 && b >= 0) {
        const range = list.slice(Math.min(a, b), Math.max(a, b) + 1);
        const next = event.metaKey || event.ctrlKey ? new Set(chosen()) : new Set<Photo>();
        for (const x of range) next.add(x);
        setChosen(next);
        return;
      }
    }
    if (event.metaKey || event.ctrlKey || selecting()) {
      const next = new Set(chosen());
      if (next.has(p)) next.delete(p);
      else next.add(p);
      setChosen(next);
      setAnchor(p);
      return;
    }
    setChosen(new Set([p]));
    setAnchor(p);
    show(t);
  };
  const clear = () => {
    setChosen(new Set<Photo>());
    setAnchor(null);
    setMoving(false);
  };
  const go = (p: Place) => {
    setPlace(p);
    clear();
  };

  /* The bar's actions. Each turns a mark on for the selection, or off when
     every selected frame has it. */
  const done = (text: string) => {
    engine.changed();
    engine.toast(text);
  };
  const toggle = (key: 'picked' | 'rejected' | 'protect', on: string, off: string) => {
    const ps = selection();
    const all = ps.every((p) => p[key]);
    for (const p of ps) {
      p[key] = !all;
      if (!all && key === 'picked') p.rejected = false;
      if (!all && key === 'rejected') p.picked = false;
    }
    done(`${frames(ps.length)} ${all ? off : on}`);
  };
  const rate = (r: number) => {
    const ps = selection();
    const all = ps.every((p) => p.rating === r);
    for (const p of ps) p.rating = all ? 0 : r;
    done(all ? `${frames(ps.length)} NOT RATED` : `${frames(ps.length)} RATED ${'★'.repeat(r)}`);
  };
  const newFolder = (): Folder | null => {
    const no = Math.max(...engine.folders.map((f) => f.no)) + 1;
    if (no > 999) {
      engine.toast('NO MORE FOLDER NUMBERS');
      return null;
    }
    const folder = { no, name: '_FUJI' };
    engine.folders = [...engine.folders, folder];
    return folder;
  };
  const moveTo = (folder: Folder | null) => {
    setMoving(false);
    if (!folder) return;
    const ps = selection();
    for (const p of ps) p.folder = folder.no;
    done(`${frames(ps.length)} MOVED TO ${folderName(folder)}`);
  };
  const erase = () => {
    const ps = selection();
    const free = ps.filter((p) => !p.protect);
    if (!free.length) {
      engine.toast('PROTECTED FRAMES ARE NOT ERASED');
      return;
    }
    const versioned = free.filter((p) => (engine.versions?.saved(p) ?? 0) > 0).length;
    const kept = ps.length - free.length;
    const run = (withVersions: boolean) => {
      const n = engine.eraseFrames(free, withVersions);
      clear();
      engine.toast(
        withVersions || !versioned ? `${frames(n)} ERASED` : `${frames(n)} ERASED · VERSIONS KEPT`,
      );
    };
    const message = [
      `${some(free.length)} will be erased.`,
      kept ? `${some(kept)} protected will stay.` : '',
      versioned ? `${some(versioned)} with saved versions.` : '',
    ]
      .filter(Boolean)
      .join('\n');
    const cancel = { label: 'CANCEL', run: () => {} };
    setAsking({
      focus: 0,
      question: {
        title: free.length === 1 ? 'ERASE FRAME' : `ERASE ${free.length} FRAMES`,
        message,
        safe: 0,
        answers: versioned
          ? [
              cancel,
              { label: 'ERASE · KEEP VERSIONS', destroys: true, run: () => run(false) },
              { label: 'ERASE WITH VERSIONS', destroys: true, run: () => run(true) },
            ]
          : [cancel, { label: 'ERASE', destroys: true, run: () => run(false) }],
      },
    });
  };
  const answer = (index: number) => {
    const q = asking();
    setAsking(null);
    q?.question.answers[index]?.run();
  };

  const places: readonly { place: Place; svg: string }[] = [
    { place: { kind: 'all' }, svg: LIBRARY_TABS[0].svg },
    { place: { kind: 'picks' }, svg: LIBRARY_TABS[1].svg },
    { place: { kind: 'edits' }, svg: LIBRARY_TABS[2].svg },
  ];

  const placeButton = (b: { place: Place; svg?: string }) => (
    <button
      type="button"
      class="cz-place"
      data-on={samePlace(place(), b.place) ? '' : undefined}
      aria-label={placeName(b.place)}
      onClick={() => go(b.place)}
    >
      <Show when={b.svg}>{(svg) => <span class="cz-place-icon" innerHTML={svg()} />}</Show>
      <span class="cz-place-name">{placeName(b.place)}</span>
      <span class="cz-place-count">{count(b.place)}</span>
    </button>
  );

  const tileView = (tile: Tile) => {
    const p = tile.photo;
    const name = () => {
      rev();
      return fno(p);
    };
    const version = () => {
      rev();
      const list = engine.versions?.list(p) ?? [];
      return tile.version !== undefined
        ? list[tile.version]?.name
        : list.length > 1
          ? String(list.length)
          : undefined;
    };
    return (
      <button
        type="button"
        class="cz-tile"
        aria-label={name()}
        aria-pressed={isChosen(p) ? 'true' : 'false'}
        data-chosen={isChosen(p) ? '' : undefined}
        data-shown={shown(tile) ? '' : undefined}
        onClick={(event) => choose(tile, event)}
      >
        <span
          class="cz-pic"
          innerHTML={(() => {
            rev();
            return engine.picture(p, tile.version);
          })()}
        />
        <span class="cz-marks">
          <PhotoMark
            mark={(() => {
              rev();
              return p.picked ? 'pick' : p.rejected ? 'reject' : null;
            })()}
          />
        </span>
        <Show when={selecting() || isChosen(p)}>
          <span class="cz-check k-round" data-on={isChosen(p) ? '' : undefined}>
            <Show when={isChosen(p)}>
              <span innerHTML={ICONS.check('#fff', 12)} />
            </Show>
          </span>
        </Show>
        <Show when={version()}>
          {(v) => (
            <span class="cz-badge">
              <span innerHTML={ICONS.versions('#fff', 14)} />
              {v()}
            </span>
          )}
        </Show>
        <Show when={p.type === 'movie'}>
          <span class="cz-badge cz-badge-left">{fmtDur(p.dur)}</span>
        </Show>
        <span class="cz-caption">
          <span>{name()}</span>
          <span class="cz-caption-marks">
            <Show
              when={(() => {
                rev();
                return p.protect;
              })()}
            >
              <span innerHTML={ICONS.lock(13)} />
            </Show>
            {(() => {
              rev();
              return '★'.repeat(p.rating);
            })()}
          </span>
        </span>
      </button>
    );
  };

  return (
    <div class="cz">
      <nav class="cz-side" aria-label="Places">
        <For each={places}>{(b) => placeButton(b)}</For>
        <div class="cz-side-head">FOLDERS</div>
        <For each={folders()}>{(f) => placeButton({ place: { kind: 'folder', no: f.no } })}</For>
        <button
          type="button"
          class="cz-place cz-new"
          onClick={() => {
            const f = newFolder();
            if (f) done(`${folderName(f)} MADE`);
          }}
        >
          <span class="cz-place-name">NEW FOLDER</span>
        </button>
      </nav>
      <section class="cz-main">
        <header class="cz-head">
          <Show
            when={selection().length}
            fallback={
              <>
                <h2 class="cz-title">{placeName(place())}</h2>
                <span class="cz-count">{frames(count(place()))}</span>
                <span class="cz-grow" />
                <Show when={place().kind !== 'edits'}>
                  <div class="cz-seg" role="radiogroup" aria-label="Sort">
                    <For each={SORTS}>
                      {([s, label]) => (
                        <button
                          type="button"
                          role="radio"
                          aria-checked={sort() === s ? 'true' : 'false'}
                          data-on={sort() === s ? '' : undefined}
                          onClick={() => setSort(s)}
                        >
                          {label}
                        </button>
                      )}
                    </For>
                  </div>
                </Show>
                <button
                  type="button"
                  class="cz-act"
                  data-on={selecting() ? '' : undefined}
                  onClick={() => setSelecting(!selecting())}
                >
                  SELECT
                </button>
              </>
            }
          >
            {(n) => (
              <>
                <h2 class="cz-title">{n()} SELECTED</h2>
                <span class="cz-grow" />
                <button
                  type="button"
                  class="cz-act"
                  onClick={() => toggle('picked', 'PICKED', 'NOT PICKED')}
                >
                  PICK
                </button>
                <button
                  type="button"
                  class="cz-act"
                  onClick={() => toggle('rejected', 'MARKED REJECT', 'NOT REJECTED')}
                >
                  REJECT
                </button>
                <span class="cz-stars" role="group" aria-label="Rating">
                  <For each={[1, 2, 3, 4, 5]}>
                    {(r) => (
                      <button
                        type="button"
                        aria-label={`Rate ${r}`}
                        data-on={selection().every((p) => p.rating >= r) ? '' : undefined}
                        onClick={() => rate(r)}
                        innerHTML={ICONS.star(
                          selection().every((p) => p.rating >= r),
                          20,
                        )}
                      />
                    )}
                  </For>
                </span>
                <button
                  type="button"
                  class="cz-act"
                  onClick={() => toggle('protect', 'PROTECTED', 'NOT PROTECTED')}
                >
                  PROTECT
                </button>
                <span class="cz-menu-anchor">
                  <button
                    type="button"
                    class="cz-act"
                    data-on={moving() ? '' : undefined}
                    onClick={() => setMoving(!moving())}
                  >
                    MOVE TO FOLDER
                  </button>
                  <Show when={moving()}>
                    <div class="cz-menu" role="menu">
                      <For each={folders()}>
                        {(f) => (
                          <button type="button" role="menuitem" onClick={() => moveTo(f)}>
                            {folderName(f)}
                          </button>
                        )}
                      </For>
                      <button type="button" role="menuitem" onClick={() => moveTo(newFolder())}>
                        NEW FOLDER
                      </button>
                    </div>
                  </Show>
                </span>
                <button type="button" class="cz-act cz-warn" onClick={erase}>
                  ERASE
                </button>
                <button type="button" class="cz-act" aria-label="Clear selection" onClick={clear}>
                  DONE
                </button>
              </>
            )}
          </Show>
        </header>
        <div class="cz-grid">
          <For each={entries()}>
            {(entry) =>
              'head' in entry ? <div class="cz-section">{entry.head}</div> : tileView(entry)
            }
          </For>
        </div>
      </section>
      <Show when={asking()}>
        {(a) => (
          <div class="cz-scrim">
            <QuestionView question={a().question} focus={a().focus} tap={answer} />
          </div>
        )}
      </Show>
    </div>
  );
}
