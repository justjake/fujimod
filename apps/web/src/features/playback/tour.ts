import type { HintSlotId, KeyCode, UiSnapshot } from './types';

export type TourStepId =
  | 'burst'
  | 'compare'
  | 'qgroup'
  | 'recipe'
  | 'library'
  | 'rejects'
  | 'styles';

export interface TourStep {
  readonly id: TourStepId;
  readonly title: string;
  readonly prompt: (snap: UiSnapshot) => string;
  readonly targets: (snap: UiSnapshot) => readonly KeyCode[];
  readonly done: (snap: UiSnapshot) => boolean;
}

export const TOUR_STEPS: readonly TourStep[] = [
  {
    id: 'burst',
    title: 'Grouped bursts',
    prompt: (s) => {
      if (s.inGroup) {
        return 'Strip open — step frames with ◀ ▶, tap AE-L to pick, or Fn to set the cover frame.';
      }
      if (s.view === 'stack') {
        return 'Full burst grid — move with ◀ ▶ and tap AE-L to pick favorites.';
      }
      if (!s.onGroup) {
        return 'Press ▶ to step to the otter burst, then ▲ for the burst strip.';
      }
      return 'Press ▲ to step through the burst strip (or OK for the full grid).';
    },
    targets: (s) => {
      if (s.inGroup) return ['right'];
      if (s.view === 'stack') return [];
      return s.onGroup ? ['up'] : ['right'];
    },
    done: (s) => s.inGroup || s.view === 'stack',
  },
  {
    id: 'compare',
    title: 'Side-by-side compare',
    prompt: (s) => {
      if (s.view !== 'compare') {
        return 'Press AF-L to compare burst frames side-by-side.';
      }
      if (s.compareZoom <= 1) {
        return 'Turn REAR right to zoom both frames together, or FRONT dial to swap frames.';
      }
      return `Zoomed ${s.compareZoom}× linked — drag or use arrows to pan together, or AF-L to unlink.`;
    },
    targets: (s) => {
      if (s.view !== 'compare') return ['afl'];
      return s.compareZoom <= 1 ? ['rr'] : ['fr'];
    },
    done: (s) => s.view === 'compare',
  },
  {
    id: 'qgroup',
    title: 'Q quick actions',
    prompt: (s) => {
      if (s.view === 'slotpick') {
        return 'Pick any C1–C7 slot with ▲ ▼ and OK to save the recipe (DISP cancels).';
      }
      if (s.view === 'actions' || s.view === 'qpage') {
        return 'Use ▲ ▼ and OK to reject unpicked frames, save recipes to C1–C7, or turn FRONT to switch scope.';
      }
      return 'Press Q for quick actions — batch-reject unpicked frames or save recipes to C1–C7.';
    },
    targets: (s) => {
      if (s.view === 'slotpick') return ['back'];
      if (s.view === 'actions' || s.view === 'qpage') return ['down'];
      return ['q'];
    },
    done: (s) => s.view === 'actions' || s.view === 'qpage' || s.view === 'slotpick',
  },
  {
    id: 'recipe',
    title: 'Histogram & recipe',
    prompt: (s) => {
      if (s.view === 'single' && s.disp === 2) {
        return 'Press OK to cycle RECIPE / CAMERA / FILE tabs, or ▲ for the burst strip.';
      }
      if (s.view === 'single' && s.disp === 1) {
        return 'Clean view — press DISP once more for Histogram & Recipe.';
      }
      return 'Press DISP twice to cycle Clean → Histogram & Recipe.';
    },
    targets: (s) => (s.view === 'single' && s.disp === 2 ? ['ok'] : ['back']),
    done: (s) => s.view === 'single' && s.disp === 2,
  },
  {
    id: 'library',
    title: 'Library & Calendar',
    prompt: (s) => {
      if (s.view !== 'lib') {
        return 'Turn REAR left to zoom out to the Library.';
      }
      if (s.libTab === 2) {
        return 'Calendar view — pick a day with ◀ ▶ and OK, or press DISP to return.';
      }
      return 'Turn REAR to resize the grid, press Fn for flat view, or turn FRONT right for Picks & Calendar.';
    },
    targets: (s) => {
      if (s.view !== 'lib') return ['rl'];
      return s.libTab === 2 ? ['ok'] : ['fr'];
    },
    done: (s) => s.view === 'lib',
  },
  {
    id: 'rejects',
    title: 'Safe soft-rejects',
    prompt: (s) => {
      if (s.view === 'rejects') {
        return 'Reject Review grid — tap ERASE to un-reject any frame, or Q to erase all.';
      }
      if (s.view === 'erase' || s.view === 'purge') {
        return 'Move up to ERASE REJECTS and press OK to review rejected frames before deleting.';
      }
      if (s.rejectCount > 0) {
        return 'Soft-rejected (nothing deleted) — hold ERASE to open the Erase & Reject Review menu.';
      }
      return 'Tap ERASE to soft-reject a frame safely, then hold ERASE to review & clear rejects.';
    },
    targets: (s) => {
      if (s.view === 'rejects') return [];
      if (s.view === 'erase' || s.view === 'purge') return ['up'];
      return ['erase'];
    },
    done: (s) =>
      s.rejectCount > 0 || s.view === 'erase' || s.view === 'purge' || s.view === 'rejects',
  },
  {
    id: 'styles',
    title: 'Themes & HUD',
    prompt: () => 'Try Fuji dark, Focal, and Glass themes or Photo HUD styles in Display below.',
    targets: () => [],
    done: (s) => s.options.theme !== 'fuji' || s.options.hudStyle !== 'soft',
  },
];

export interface TourFollowState {
  readonly idx: number;
  /** Step whose scene the viewer entered by their own key presses. */
  readonly active: TourStepId | null;
}

/** Keep the tour bar on the step the viewer is working on.
 *
 * Entering a step's scene shows that step, even out of order. Leaving the
 * scene of a finished step moves on to the next unfinished one. Steps that
 * stay satisfied (a soft-reject, a changed theme) do not hold the bar. */
export function followTour(
  prev: UiSnapshot,
  next: UiSnapshot,
  state: TourFollowState,
  done: readonly TourStepId[],
): TourFollowState {
  const cur = TOUR_STEPS[state.idx] ?? TOUR_STEPS[0];
  const entered = TOUR_STEPS.filter((step) => step.done(next) && !step.done(prev));
  if (entered.some((step) => step.id === cur.id)) return { idx: state.idx, active: cur.id };
  if (entered.length) {
    const step = entered[0];
    return { idx: TOUR_STEPS.indexOf(step), active: step.id };
  }
  if (state.active === cur.id && done.includes(cur.id) && !cur.done(next)) {
    for (let k = 1; k < TOUR_STEPS.length; k++) {
      const idx = (state.idx + k) % TOUR_STEPS.length;
      if (!done.includes(TOUR_STEPS[idx].id)) return { idx, active: null };
    }
    return { idx: state.idx, active: null };
  }
  return state;
}

export function hintSlotKey(id: HintSlotId, snap: UiSnapshot): KeyCode {
  switch (id) {
    case 'lr':
      return 'right';
    case 'ud':
      if (snap.view === 'single') return snap.inGroup ? 'down' : 'up';
      return 'down';
    case 'ok':
      return 'ok';
    case 'disp':
      return 'back';
    case 'rd':
      return snap.view === 'compare' || snap.view === 'zoom' ? 'rr' : 'rl';
    case 'rp':
      return 'rp';
    case 'fd':
      return 'fr';
    case 'q':
      return 'q';
    case 'fn':
      return 'fn';
    case 'ael':
      return 'ael';
    case 'afl':
      return 'afl';
    case 'erase':
      return 'erase';
  }
}
