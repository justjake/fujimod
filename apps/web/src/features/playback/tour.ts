import type { HintSlotId, KeyCode, UiSnapshot } from './types';

export type TourStepId =
  | 'burst'
  | 'compare'
  | 'qgroup'
  | 'develop'
  | 'crop'
  | 'slots'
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
        return 'Strip open — step frames with ◀ ▶, press ▲ for Burst Grid, AE-L to pick, or ▼ / DISP to exit.';
      }
      if (s.view === 'stack') {
        return 'Full burst grid — move with ◀ ▶, tap AE-L to pick, or press DISP to return to the strip.';
      }
      if (!s.onGroup) {
        return 'Press ▶ to step to the otter burst, then ▲ to open the burst strip.';
      }
      return 'Press ▲ to open the burst strip (and ▲ again for the full Burst Grid).';
    },
    targets: (s) => {
      if (s.editorOpen) return [];
      if (s.inGroup) return ['right'];
      if (s.view === 'stack') return [];
      return s.onGroup ? ['up'] : ['right'];
    },
    done: (s) => !s.editorOpen && (s.inGroup || s.view === 'stack'),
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
      if (s.editorOpen) return [];
      if (s.view !== 'compare') return ['afl'];
      return s.compareZoom <= 1 ? ['rr'] : ['fr'];
    },
    done: (s) => !s.editorOpen && s.view === 'compare',
  },
  {
    id: 'qgroup',
    title: 'Playback actions',
    prompt: (s) => {
      if (s.view === 'slotpick') {
        return 'Pick any C1–C7 slot with ▲ ▼ and OK to save the recipe (DISP cancels).';
      }
      if (s.view === 'actions') {
        return 'Use ▲ ▼ and OK to reject unpicked frames, save recipes to C1–C7, or turn FRONT to return to the frame.';
      }
      if (s.view === 'frame') {
        return s.onGroup
          ? 'Press Fn for the whole burst: reject unpicked frames, save recipes to C1–C7.'
          : 'Use ◀ ▶ and OK to pick, rate, protect or reject; RECIPE saves to C1–C7.';
      }
      return 'Press MENU/OK on any photo or stack for THIS FRAME — pick, rate, protect, reject, or save a recipe to C1–C7.';
    },
    targets: (s) => {
      if (s.editorOpen) return [];
      if (s.view === 'slotpick') return ['back'];
      if (s.view === 'actions') return ['down'];
      if (s.view === 'frame') return s.onGroup ? ['fn'] : ['right'];
      return ['ok'];
    },
    done: (s) =>
      !s.editorOpen && (s.view === 'actions' || s.view === 'frame' || s.view === 'slotpick'),
  },
  {
    id: 'develop',
    title: 'Custom Settings & RAW',
    prompt: (s) => {
      if (!s.editorOpen) {
        return 'Press Q on any RAW photo (just like stock Fuji) to open the Custom Settings & Film Editor.';
      }
      if (s.editorCompare) {
        return 'A|B split active — turn FRONT to swap the B variant, drag the divider, or press Q / PLAY to return.';
      }
      if (s.editorFilmExpanded) {
        return 'Film tools expanded — tweak Tone Curve, Chroma, Color Mix, or press AF-L for A|B compare.';
      }
      return 'Live editor open — dial Film Sim with ◀ ▶, press OK for Film tools, AF-L for A|B, or Q to return.';
    },
    targets: (s) => {
      if (!s.editorOpen) return ['q'];
      if (!s.editorCompare) return ['afl'];
      return ['fr'];
    },
    done: (s) => Boolean(s.editorOpen),
  },
  {
    id: 'crop',
    title: 'Crop & straighten',
    prompt: (s) => {
      if (!s.editorOpen) {
        return 'Press Q on a RAW photo, then open CROP below the variants.';
      }
      if (s.editorCropped) {
        return 'Cropped. POSITION and SIZE place the frame; RESET CROP undoes it.';
      }
      return 'Open CROP and pick a shape with ◀ ▶.';
    },
    targets: (s) => {
      if (!s.editorOpen) return ['q'];
      return s.editorCropped ? ['back'] : ['right'];
    },
    done: (s) => Boolean(s.editorOpen && s.editorCropped),
  },
  {
    id: 'slots',
    title: 'Custom settings',
    prompt: (s) => {
      if (!s.editorOpen) {
        return 'Press Q on a RAW photo, then open CUSTOM SETTINGS.';
      }
      if (s.editorSlotApplied) {
        return "Applied as a new variant. SAVE TO C… keeps the shot's look in a slot.";
      }
      return 'In CUSTOM SETTINGS, pick C1–C7 and press OK to apply it.';
    },
    targets: (s) => {
      if (!s.editorOpen) return ['q'];
      return s.editorSlotApplied ? ['back'] : ['up'];
    },
    done: (s) => Boolean(s.editorOpen && s.editorSlotApplied),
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
      return 'Press DISP twice at top level to cycle Clean → Histogram & Recipe.';
    },
    targets: (s) => {
      if (s.editorOpen) return [];
      return s.view === 'single' && s.disp === 2 ? ['ok'] : ['back'];
    },
    done: (s) => !s.editorOpen && s.view === 'single' && s.disp === 2,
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
      if (s.editorOpen) return [];
      if (s.view !== 'lib') return ['rl'];
      return s.libTab === 2 ? ['ok'] : ['fr'];
    },
    done: (s) => !s.editorOpen && s.view === 'lib',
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
      if (s.editorOpen) return [];
      if (s.view === 'rejects') return [];
      if (s.view === 'erase' || s.view === 'purge') return ['up'];
      return ['erase'];
    },
    done: (s) =>
      !s.editorOpen &&
      (s.rejectCount > 0 || s.view === 'erase' || s.view === 'purge' || s.view === 'rejects'),
  },
  {
    id: 'styles',
    title: 'Themes & HUD',
    prompt: () =>
      'Try the EMBOSSED, BLACK, HIGH CONTRAST and GLASS themes below — they style both Playback and the Custom Settings Editor.',
    targets: () => [],
    done: (s) => s.options.theme !== 'black' || s.options.hudStyle !== 'soft',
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
  if (snap.editorOpen) {
    switch (id) {
      case 'lr':
        return 'right';
      case 'ud':
        return 'down';
      case 'ok':
        return 'ok';
      case 'disp':
        return 'back';
      case 'rd':
        return 'rr';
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
  switch (id) {
    case 'lr':
      return 'right';
    case 'ud':
      if (snap.view === 'single') {
        const label = snap.hints.ud ?? '';
        if (label.startsWith('▼')) return 'down';
        return 'up';
      }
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
