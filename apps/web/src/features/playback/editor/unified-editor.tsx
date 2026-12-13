import { For, Show, createEffect, createMemo, createSignal, onSettled, untrack } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { Artwork, Monogram, stockArtwork } from '../../../design/artwork';
import { Scroller, reveal } from '../../../design/column';
import { Chevron, Choice, Dial, Slider, signed, type ChoiceItem } from '../../../design/controls';
import { designLook, isMenuLook } from '../../../design/looks';
import {
  CHOSEN,
  EDITED,
  FINE,
  FOCUS_RING,
  GLASS,
  HEAD,
  NOTE,
  RAIL_SURFACE,
  SELECTED,
  SMALL,
  TEXT,
  TRACK,
  VALUE,
} from '../../../design/materials';
import { NumberPad } from '../../../design/numberpad';
import { AnchoredFlyOut, FlyOut, PickerList, flyOutListHeight } from '../../../design/picker';
import { Card, KeyHint } from '../../../design/screen';
import { LegendBar } from '../../../design/kit/pieces';
import type { Legend } from '../../../design/kit/terms';
import { GUIDES, GuideArt } from './guides';
import {
  ANGLE_MAX,
  ANGLE_STEP,
  ASPECTS,
  CROP_GRID,
  FULL_CROP,
  PHOTO_H,
  PHOTO_W,
  aspectIndex,
  isCropItem,
  isFullFrame,
  straightened,
  turned,
  withAspect,
  type Crop,
  type CropItem,
} from './crop';
import { CropStage } from './crop-stage';
import { CUSTOM_SLOTS, type CustomSlot } from '../types';
import { RailIcon, RowIconView } from './icons';
import '../../../design/design.css';

import {
  ColorWheel,
  CurveChannelTabs,
  CurveGraph,
  ExpandIcon,
  NumbersSheet,
  Scope,
  Swatch,
  ToneGraph,
  knotReadout,
} from './film-tools';
import {
  AUTO_UPDATE,
  PLACES,
  PROTECT,
  SETTING_CONTROL,
  SETTING_CONTROL_CHOICES,
  setControl,
  moveTo,
  BAND_NAMES,
  BASES,
  CHROMA_SCALES,
  CONTENT,
  FILM_TOOLS,
  FILM_TOOL_NAMES,
  MIX,
  PICTURE_LEFT,
  RAIL,
  RAW_DEFAULT,
  RAW_OPTIONS,
  RECIPE_SETTINGS,
  SCROLLER,
  SETTING_GROUPS,
  SETTING_GROUP_TITLES,
  SPLIT,
  activeFilmEntry,
  activeRawFrame,
  baseFilm,
  cloneFilm,
  EXPOSURE_STEPS,
  cropGuideOf,
  isCustomSlot,
  type SavedRecipe,
  type RawItem,
  FRAME_GRID,
  revertToAsShot,
  openFrameActions,
  copyChoice,
  copySources,
  enterSection,
  fmtStep,
  groupSource,
  isFilmDirty,
  isFilmToolEdited,
  isInFilmArea,
  isRecipeDirty,
  mixScales,
  openSaveFilmKeyboard,
  padTarget,
  padText,
  press,
  pressPad,
  requestFilmSelect,
  requestReflectShootingCond,
  resetFilmEdits,
  rowsByIcon,
  setAutoUpdate,
  sectionOfFocus,
  settingValueName,
  stateRaws,
  stateSavedRecipes,
  copyFromSource,
  updateCardFilm,
  visibleTopSections,
  type ChoiceSetting,
  type Film,
  type FilmFileItem,
  type FilmTool,
  type RailId,
  type RawFrame,
  type RecipeItem,
  type RecipeSetting,
  type SettingGroupId,
  type SliderSetting,
  type TopSection,
  type UnifiedState,
} from './model';
import {
  FilmSwitchModal,
  Keyboard,
  RAW_STRIP_BAND,
  RawStrip,
  ReflectConfirmModal,
  SHIFT_CAPTION,
  SHIFT_HEIGHT,
  ShiftGrid,
} from './overlays';
import {
  Picture,
  clampPreviewPan,
  photoPlacement,
  previewTransformMetrics,
  shotOf,
  useHistogram,
} from './picture';
import { useScreen } from '../../../design/kit/screen';
import { editorLayout, sheetArea, sheetPushesBack, splitAt } from './screen';
import { areaStyle, besideRow, versionName } from './sheets';

/* ---- Constants ------------------------------------------------------------------- */

const AMBER = EDITED;
const ROW_H = 48;
const ICON_COL = 44;
const ROW_INSET = { top: 4, bottom: 4, right: 4 };

/** The plate themes (or a playback theme that asks for them) draw each row
 * as one plate the full width of the column, which takes the focus; GLASS
 * leaves the focus to the control's card. */
const isFlush = (override?: boolean) => override ?? isMenuLook(designLook().look);
/** The column's edge lines at its right; full-width rows stop short of them, so a focus ring
 * is never cut where the column ends. */
const COLUMN_EDGE = 2;
/** The legend chips' band at the picture's foot. */
const LEGEND_BAND = 52;
/** A row's width: the whole column in flush mode, the column inside its margins otherwise. */
/** A row's width in a tools column `column` wide. */
const rowWidthFor = (flush: boolean, column: number) =>
  flush ? column - COLUMN_EDGE : column - (SCROLLER - CONTENT);
/** A strip or slider's width in its row, the same distance from the row's right edge as from
 * its top and bottom. */
const controlWidthFor = (flush: boolean, column: number) =>
  rowWidthFor(flush, column) - ICON_COL - ROW_INSET.right;
const BLEED = 'var(--m-group-margin, 0px) var(--m-group-margin-end, var(--m-group-margin, 0px))';
const BLEED_WIDTH =
  'calc(100% - var(--m-group-margin, 0px) - var(--m-group-margin-end, var(--m-group-margin, 0px)))';
const FULL_BLEED: JSX.CSSProperties = { 'margin-inline': BLEED };
/** The white balance row's shift readout, at the row's right end. */
const SHIFT_READOUT = 50;

const GROUP_CARD_STYLE: JSX.CSSProperties = {
  background: 'var(--m-group)',
  'box-shadow': 'var(--m-group-edge)',
  'margin-inline': BLEED,
};

const CELL = (focused: boolean): JSX.CSSProperties => ({
  background: focused ? 'var(--m-focus)' : 'var(--m-cell)',
  'border-radius': 'var(--m-radius-cell, 11px)',
  'box-shadow': focused ? 'var(--m-focus-edge)' : 'var(--m-cell-edge)',
});

const RECESSED_WELL_STYLE: JSX.CSSProperties = {
  background: 'var(--m-subpanel)',
  'box-shadow': 'var(--m-subpanel-edge)',
};

const RAIL_CAPSULE_STYLE: JSX.CSSProperties = {
  background: 'var(--m-subpanel)',
  'box-shadow': 'var(--m-rail-capsule-edge)',
};

/* ---- Row icons ------------------------------------------------------------------- */

function VariantsRowIcon(props: { color: string }) {
  return (
    <svg
      viewBox="0 0 45 30"
      class="h-[24px] w-[36px] shrink-0"
      style={{ color: props.color }}
      fill="currentColor"
      aria-hidden="true"
    >
      <path
        fill-rule="evenodd"
        d="M3 0H41C42.66 0 44 1.34 44 3V27C44 28.66 42.66 30 41 30H3C1.34 30 0 28.66 0 27V3C0 1.34 1.34 0 3 0ZM6.5 20.5V5C6.5 4.17 7.17 3.5 8 3.5H30C30.83 3.5 31.5 4.17 31.5 5V6.8H9.8V20.5ZM13.6 9H35.9C36.78 9 37.5 9.72 37.5 10.6V24.9C37.5 25.78 36.78 26.5 35.9 26.5H13.6C12.72 26.5 12 25.78 12 24.9V10.6C12 9.72 12.72 9 13.6 9ZM14.6 11.6H34.9V22.2L29.6 17.2L26.8 19.9L22.0 15.3L14.6 22.6ZM17.4 12.9A1.5 1.5 0 1 1 17.4 15.9A1.5 1.5 0 1 1 17.4 12.9Z"
      />
    </svg>
  );
}

/* ---- Section heading: its rail icon, a small title, a status and the disclosure arrow --- */

function SectionHeading(props: {
  icon: RailId;
  title: string;
  collapsed: boolean;
  focused?: boolean;
  onToggle: () => void;
  /** Beside the arrow: a status. */
  accessory?: JSX.Element;
  /** A line above, between this closed section and the closed one before it. */
  divided?: boolean;
}) {
  /* The whole heading is the control: a tap anywhere on it, or OK while it holds the focus,
     opens or closes its section, so the whole heading takes the highlight. An open section's
     heading is brighter, and its arrow has turned down. */
  const ink = () => (props.collapsed ? 0.56 : 0.86);
  return (
    <button
      type="button"
      aria-expanded={props.collapsed ? 'false' : 'true'}
      data-focused={props.focused ? '' : undefined}
      class="relative flex h-[26px] items-center text-left"
      style={{
        width: BLEED_WIDTH,
        'margin-inline': BLEED,
        ...(props.focused
          ? { background: 'var(--m-focus)', 'box-shadow': 'var(--m-focus-edge)' }
          : {}),
      }}
      onClick={() => props.onToggle()}
    >
      {/* Midway between the two headings: each section pads 4px. Two pixels tall,
          for the themes whose divider is a groove of two lines. */}
      <Show when={props.divided}>
        <span
          class="pointer-events-none absolute inset-x-0 top-[-5px] h-[2px]"
          style={{ 'box-shadow': 'var(--m-divider)' }}
        />
      </Show>
      <span class="flex shrink-0 items-center justify-center" style={{ width: `${ICON_COL}px` }}>
        <RailIcon id={props.icon} color={`rgb(255 255 255 / ${ink() - 0.08})`} size={17} />
      </span>
      <span
        class={`grow font-semibold tracking-[0.09em] whitespace-nowrap transition-colors duration-200 ${HEAD}`}
        style={{ color: `rgb(255 255 255 / ${ink()})` }}
      >
        {props.title}
      </span>
      {props.accessory}
      <span
        class="flex h-full w-[30px] shrink-0 items-center justify-center"
        style={{
          transform: props.collapsed ? 'none' : 'rotate(90deg)',
          transition: 'transform 200ms cubic-bezier(0.2, 0.8, 0.2, 1)',
        }}
      >
        <Chevron dir="right" size={10} color={`rgb(255 255 255 / ${ink() - 0.06})`} />
      </span>
    </button>
  );
}

/* A section's rows, revealed as it opens and folded away as it closes. The rows are built
   when the section first opens and dropped once it has closed. */
function Reveal(props: { open: boolean; children: JSX.Element }) {
  const DURATION = 200;
  const [mounted, setMounted] = createSignal(untrack(() => props.open));
  const [shown, setShown] = createSignal(untrack(() => props.open));
  let timer = 0;
  createEffect(
    () => props.open,
    (open) => {
      window.clearTimeout(timer);
      if (open) {
        setMounted(true);
        requestAnimationFrame(() => requestAnimationFrame(() => setShown(true)));
      } else {
        setShown(false);
        timer = window.setTimeout(() => setMounted(false), DURATION);
      }
    },
  );
  return (
    <Show when={mounted()}>
      <div
        class="grid"
        style={{
          'grid-template-rows': shown() ? '1fr' : '0fr',
          opacity: shown() ? 1 : 0,
          transition: `grid-template-rows ${DURATION}ms cubic-bezier(0.2, 0.8, 0.2, 1), opacity ${DURATION}ms ease-out`,
        }}
      >
        {/* The clip reaches the column's edges, so full-width rows are not cut at their sides. */}
        <div class="-mx-[6px] min-h-0 overflow-hidden px-[6px]">{props.children}</div>
      </div>
    </Show>
  );
}

function EditedDot() {
  return <span class="size-[6px] shrink-0 rounded-full" style={{ background: AMBER }} />;
}

function SlotBadge(props: { slot: string }) {
  return (
    <span
      hidden={!props.slot}
      class="flex h-[19px] shrink-0 items-center rounded-[4px] px-[4px] text-[13px] leading-none font-semibold tracking-[0.03em]"
      style={{
        'box-shadow': 'inset 0 0 0 1.5px rgb(255 255 255 / 0.55)',
        color: 'rgb(255 255 255 / 0.7)',
      }}
    >
      {props.slot}
    </span>
  );
}

/* ---- A menu row in a grid: a small label over its value, or an action's name alone -- */

function MenuTile(props: {
  label?: string;
  value: JSX.Element;
  focused: boolean;
  /** Dim: nothing to do here now. */
  idle?: boolean;
  edited?: boolean;
  /** The value is typed by the owner, so it can be any length. */
  typed?: boolean;
  /** OK opens something: a list, the keyboard, another screen. */
  opens?: boolean;
  /** The row spans both columns. */
  wide?: boolean;
  /** The plate takes the accent color: the action is done. */
  accent?: boolean;
  anchor?: string;
  run: () => void;
}) {
  return (
    <button
      type="button"
      data-anchor={props.anchor}
      data-focused={props.focused ? '' : undefined}
      class={`relative flex h-[46px] min-w-0 items-center gap-[6px] pr-[8px] pl-[12px] text-left ${props.wide ? 'col-span-2' : ''}`}
      style={{
        ...CELL(props.focused),
        ...(props.accent ? { background: 'var(--m-accent)' } : {}),
      }}
      onClick={() => props.run()}
    >
      <span class="flex min-w-0 grow flex-col gap-[4px]">
        <Show when={props.label}>
          <span
            class={`font-semibold tracking-[0.08em] whitespace-nowrap ${HEAD}`}
            style={{ color: 'rgb(255 255 255 / 0.5)' }}
          >
            {props.label}
          </span>
        </Show>
        {/* A typed value that outgrows its row fades at the row's end; it is never cut with
            an ellipsis. */}
        <span
          class="overflow-hidden whitespace-nowrap"
          style={{
            'mask-image': props.typed
              ? 'linear-gradient(to right, #000 calc(100% - 14px), transparent)'
              : undefined,
          }}
        >
          <span
            class="inline-flex items-center gap-[7px] text-[16px] leading-none"
            style={{ color: `rgb(255 255 255 / ${props.idle && !props.focused ? 0.3 : 0.9})` }}
          >
            {props.value}
            <Show when={props.edited}>
              <EditedDot />
            </Show>
          </span>
        </span>
      </span>
      <Show when={props.opens}>
        <Chevron dir="right" size={11} color="rgb(255 255 255 / 0.45)" />
      </Show>
    </button>
  );
}

/** A grid of menu rows, two to a line. */
function MenuGrid(props: { children: JSX.Element }) {
  return (
    <div class="grid grid-cols-2" style={{ ...GROUP_CARD_STYLE, gap: 'var(--m-group-gap)' }}>
      {props.children}
    </div>
  );
}

/* ---- The share code over the screen ------------------------------------------------ */

/* A stand-in code: the three corner marks of a QR code and a pattern drawn from the name.
   The prototype has no encoder, so this is not a code a camera can read. */
function ShareCode(props: { name: string; close: () => void }) {
  /* As dense as a camera's code for a whole file of custom settings: 77 modules a side,
     with the alignment marks a code that size has. */
  const N = 77;
  const QUIET = 4;
  const ALIGN = [6, 26, 48, 70];
  const cells = () => {
    let seed = 7;
    for (const ch of props.name) seed = (seed * 31 + ch.charCodeAt(0)) >>> 0;
    const next = () => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed / 4294967296;
    };
    const mark = (x: number, y: number, ox: number, oy: number) => {
      const dx = x - ox;
      const dy = y - oy;
      if (dx < -1 || dy < -1 || dx > 7 || dy > 7) return undefined;
      if (dx < 0 || dy < 0 || dx > 6 || dy > 6) return false;
      return dx === 0 || dy === 0 || dx === 6 || dy === 6 || (dx > 1 && dx < 5 && dy > 1 && dy < 5);
    };
    const align = (x: number, y: number) => {
      for (const cy of ALIGN)
        for (const cx of ALIGN) {
          const corner =
            (cx === 6 && cy === 6) || (cx === 6 && cy === 70) || (cx === 70 && cy === 6);
          const d = Math.max(Math.abs(x - cx), Math.abs(y - cy));
          if (!corner && d <= 2) return d !== 1;
        }
      return undefined;
    };
    let d = '';
    for (let y = 0; y < N; y++)
      for (let x = 0; x < N; x++) {
        const corner =
          mark(x, y, 0, 0) ?? mark(x, y, N - 7, 0) ?? mark(x, y, 0, N - 7) ?? align(x, y);
        const on = corner ?? (x === 6 || y === 6 ? (x + y) % 2 === 0 : next() < 0.48);
        if (on) d += `M${x} ${y}h1v1h-1z`;
      }
    return d;
  };
  /* The code takes the screen's full height at the right; its name and the way out are in
     the column left of it. */
  return (
    <div
      class="absolute inset-0 z-30 flex"
      style={{ background: '#000' }}
      onClick={() => props.close()}
    >
      <div class="flex min-w-0 grow flex-col items-start justify-between p-[16px]">
        <div class="flex flex-col items-start gap-[12px]">
          <span
            class={`font-semibold tracking-[0.09em] ${HEAD}`}
            style={{ color: 'rgb(255 255 255 / 0.6)' }}
          >
            SHOW QR CODE
          </span>
          <span class="text-[22px] leading-[1.2] font-medium" style={{ 'text-wrap': 'balance' }}>
            {props.name}
          </span>
        </div>
        <KeyHint glyph="BACK" label="CLOSE" tap={() => props.close()} />
      </div>
      <svg
        class="h-full shrink-0"
        style={{ 'aspect-ratio': '1' }}
        viewBox={`${-QUIET} ${-QUIET} ${N + 2 * QUIET} ${N + 2 * QUIET}`}
        shape-rendering="crispEdges"
      >
        <rect x={-QUIET} y={-QUIET} width={N + 2 * QUIET} height={N + 2 * QUIET} fill="#fff" />
        <path d={cells()} fill="#000" />
      </svg>
    </div>
  );
}

/* ---- SETTING CONTROL: the camera's menu of that name, as a sheet over the editor ---- */

/* A sheet as the camera's menus present one: in the sheet area, moving in from the right in the time of a page push, over a scrim, while the page
   under it shrinks and drops a little. */
const SHEET = {
  scale: 0.92,
  drop: 0.03,
  scrim: 0.4,
  ms: 500,
  curve: 'cubic-bezier(0.32, 0.72, 0, 1)',
};

function SettingControlSheet(props: {
  s: UnifiedState;
  update: (s: UnifiedState) => void;
  flush: boolean;
}) {
  const open = () => Boolean(props.s.control);
  /* Laid out from the frame before it moves in until it has moved out. */
  const [mounted, setMounted] = createSignal(false);
  const [shown, setShown] = createSignal(false);
  let leaving: ReturnType<typeof setTimeout> | undefined;
  createEffect(open, (isOpen) => {
    clearTimeout(leaving);
    if (isOpen) {
      setMounted(true);
      requestAnimationFrame(() => requestAnimationFrame(() => setShown(true)));
    } else {
      setShown(false);
      leaving = setTimeout(() => setMounted(false), SHEET.ms);
    }
  });
  /* The cursor stays where it was while the sheet moves out. */
  let last = 0;
  const at = () => {
    const control = props.s.control;
    if (control) last = control.at;
    return last;
  };
  let list: HTMLDivElement | undefined;
  /* The menu follows its cursor. */
  createEffect(at, () => {
    requestAnimationFrame(() => {
      const row = list?.querySelector<HTMLElement>('[data-focused]');
      if (list && row) reveal(list, row.offsetTop, row.offsetTop + row.offsetHeight, 44, true);
    });
  });
  const screen = useScreen();
  const close = () => props.update({ ...props.s, control: null, picker: null });
  return (
    <Show when={mounted()}>
      <div
        class="absolute inset-0"
        style={{
          background: `rgb(0 0 0 / ${SHEET.scrim})`,
          opacity: shown() ? 1 : 0,
          transition: `opacity ${SHEET.ms}ms ${SHEET.curve}`,
          'pointer-events': open() ? undefined : 'none',
        }}
        onClick={close}
      />
      <div
        class="absolute flex flex-col overflow-hidden rounded-l-[14px]"
        style={{
          ...areaStyle(sheetArea(screen())),
          background: props.flush ? 'var(--m-column)' : 'var(--m-popup)',
          'box-shadow': '-10px 0 30px rgb(0 0 0 / 0.6)',
          transform: shown() ? 'none' : 'translateX(100%)',
          transition: `transform ${SHEET.ms}ms ${SHEET.curve}`,
        }}
      >
        <div
          class="flex h-[46px] shrink-0 items-center gap-[12px] px-[14px]"
          style={{ background: 'var(--m-title)' }}
        >
          <button
            type="button"
            class="flex size-[32px] items-center justify-center text-white/70"
            onClick={close}
          >
            <Chevron dir="left" size={20} />
          </button>
          <span class={`font-semibold tracking-[0.1em] text-white ${SMALL}`}>SETTING CONTROL</span>
        </div>
        <Scroller
          ref={(element) => (list = element)}
          class="relative flex min-h-0 grow flex-col"
          style={{
            background: 'transparent',
            'box-shadow': 'none',
            'backdrop-filter': 'none',
            '-webkit-backdrop-filter': 'none',
            gap: 'var(--m-group-gap)',
            padding: 'var(--m-group-gap)',
          }}
        >
          <For each={SETTING_CONTROL}>
            {(name, row) => (
              <button
                type="button"
                data-anchor={`control-${row()}`}
                data-focused={at() === row() ? '' : undefined}
                class="flex h-[46px] shrink-0 items-center gap-[10px] pr-[12px] pl-[16px] text-left whitespace-nowrap"
                style={CELL(at() === row())}
                onClick={() =>
                  props.update({
                    ...props.s,
                    control: { at: row() },
                    picker: { kind: 'control', row: row(), at: props.s.settingControl[row()] },
                  })
                }
              >
                <span class={`grow tracking-[0.02em] ${VALUE}`}>{name}</span>
                <span class={`${VALUE}`} style={{ color: 'rgb(255 255 255 / 0.62)' }}>
                  {SETTING_CONTROL_CHOICES[props.s.settingControl[row()]]}
                </span>
                <Chevron dir="right" size={12} color="rgb(255 255 255 / 0.5)" />
              </button>
            )}
          </For>
          <div class="h-[24px] shrink-0" />
        </Scroller>
      </div>
    </Show>
  );
}

/* ---- A menu row among a film tool's controls: its name, its value and a chevron ---- */

function ToolRow(props: { name: string; value: string; focused: boolean; open: () => void }) {
  return (
    <button
      type="button"
      data-focused={props.focused ? '' : undefined}
      class="flex h-[44px] items-center gap-[10px] pr-[10px] pl-[14px] text-left whitespace-nowrap"
      style={{
        width: BLEED_WIDTH,
        'margin-inline': BLEED,
        background: props.focused ? 'var(--m-focus)' : 'var(--m-subcell, var(--m-cell))',
        'box-shadow': props.focused
          ? 'var(--m-focus-edge)'
          : 'var(--m-subcell-edge, var(--m-cell-edge))',
        'border-radius': '11px',
      }}
      onClick={() => props.open()}
    >
      <span class={`grow tracking-[0.03em] ${VALUE}`}>{props.name}</span>
      <span class={`tabular-nums ${VALUE}`} style={{ color: 'rgb(255 255 255 / 0.62)' }}>
        {props.value}
      </span>
      <Chevron dir="right" size={12} color="rgb(255 255 255 / 0.5)" />
    </button>
  );
}

/* ---- A film tool's heading: its rail icon, title and the film its settings come from --- */

function ToolHeading(props: {
  tool: FilmTool;
  s: UnifiedState;
  update: (s: UnifiedState) => void;
  focused: boolean;
}) {
  const source = () => groupSource(props.s.film, props.tool);
  return (
    <div class="mb-[3px] flex h-[30px] items-center pr-[6px]" style={{ 'margin-inline': BLEED }}>
      <span class="flex shrink-0 items-center justify-center" style={{ width: `${ICON_COL}px` }}>
        <RailIcon id={props.tool} color="rgb(255 255 255 / 0.5)" size={17} />
      </span>
      <span
        class={`grow font-semibold tracking-[0.09em] whitespace-nowrap ${HEAD}`}
        style={{ color: 'rgb(255 255 255 / 0.6)' }}
      >
        {FILM_TOOL_NAMES[props.tool]}
      </span>
      <button
        type="button"
        data-anchor={`copy-${props.tool}`}
        data-focused={props.focused ? '' : undefined}
        class="flex h-[24px] shrink-0 items-center gap-[5px] pr-[6px] pl-[8px] text-[14px] leading-none font-medium tracking-[0.04em] whitespace-nowrap"
        style={{
          background: 'var(--m-chip)',
          color: 'rgb(255 255 255 / 0.88)',
          'border-radius': 'var(--m-radius-btn, 7px)',
          'box-shadow': props.focused ? FOCUS_RING : 'var(--m-chip-edge)',
        }}
        onClick={() =>
          props.update({
            ...props.s,
            focus: { kind: 'film-tool-header', tool: props.tool },
            picker: { kind: 'copy', tool: props.tool, at: source() ?? 0 },
          })
        }
      >
        <Show when={source() === undefined}>
          <EditedDot />
        </Show>
        {source() === undefined ? 'CUSTOM' : BASES[source() as number].name}
        {/* Up and down arrows: this opens a list, it does not expand. */}
        <svg width="8" height="13" viewBox="0 0 10 16" class="shrink-0 opacity-60">
          <path
            d="M2 6l3-3 3 3M2 10l3 3 3-3"
            fill="none"
            stroke="#fff"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </button>
    </div>
  );
}

/* ---- A setting row: its icon, then its strip, slider or dial ---------------------- */

export type LayerMark = {
  recipe?: string;
  id: number;
  name: string;
  code: string;
  color: string;
  dirty: boolean;
};
export type EditorLayers = {
  context: 'live' | 'recipe' | 'raw';
  playback: () => void;

  panel: boolean;
  comparison?: { film: Film; recipe: UnifiedState['recipe']; label: string };
  quick: () => void;
  step: (l: number, by: number) => void;
  confirm: () => void;
  active: LayerMark[];
  rows: Record<string, LayerMark[]>;
  solo: string;
  choose: (index: number) => void;
  inspect: (id: string) => void;
  manage: () => void;
  action: (item: RecipeItem) => boolean;
};

function settingHold(layers: () => EditorLayers | undefined, id: () => string) {
  let timer = 0,
    x = 0,
    y = 0;
  const cancelHold = () => window.clearTimeout(timer);
  return {
    onPointerDown(e: PointerEvent) {
      if (!layers() || !e.isPrimary) return;
      x = e.clientX;
      y = e.clientY;
      cancelHold();
      timer = window.setTimeout(() => layers()?.inspect(id()), 500);
    },
    onPointerMove(e: PointerEvent) {
      if (Math.hypot(x - e.clientX, y - e.clientY) > 7) cancelHold();
    },
    onPointerCancel: cancelHold,
    onPointerLeave: cancelHold,
    onPointerUp: cancelHold,
    onContextMenu(e: MouseEvent) {
      if (layers()) {
        e.preventDefault();
        cancelHold();
        layers()?.inspect(id());
      }
    },
  };
}
function SettingRow(props: {
  layers?: EditorLayers;
  setting: RecipeSetting;
  /** The first row under an icon shows it; the rows after it share it. */
  first: boolean;
  flush: boolean;
  stepped: 'slider' | 'tape';
  s: UnifiedState;
  update: (s: UnifiedState) => void;
}) {
  const marks = () => props.layers?.rows[props.setting.id] ?? [];
  const hold = settingHold(
    () => props.layers,
    () => props.setting.id,
  );
  const isWb = props.setting.id === 'wb';
  const screen = useScreen();
  const width = () =>
    controlWidthFor(props.flush, editorLayout(screen(), false).column) - (isWb ? SHIFT_READOUT : 0);
  const controlHeight = ROW_H - ROW_INSET.top - ROW_INSET.bottom;
  const focused = () => props.s.focus.kind === 'setting' && props.s.focus.id === props.setting.id;
  const changed = () => props.s.recipe[props.setting.id] !== props.s.savedRecipe[props.setting.id];
  const wbShifted = () => props.s.recipe.shiftR !== 0 || props.s.recipe.shiftB !== 0;
  const focus = () =>
    props.update({
      ...props.s,
      filmOnly: false,
      focus: { kind: 'setting', id: props.setting.id },
      scrollTo: undefined,
    });
  const pick = (value: number) =>
    props.update({
      ...props.s,
      filmOnly: false,
      focus: { kind: 'setting', id: props.setting.id },
      recipe: { ...props.s.recipe, [props.setting.id]: value },
    });

  const items: ChoiceItem[] =
    props.setting.kind === 'choice'
      ? props.setting.choices.map((choice): ChoiceItem => {
          const src = choice.icon === undefined ? undefined : stockArtwork(choice.icon);
          return src === undefined
            ? choice.name
            : {
                name: choice.name,
                art: (ink) => (
                  <Artwork
                    src={src}
                    class="h-[22px] w-[36px]"
                    fillInk={props.setting.id === 'wb'}
                    color={ink()}
                  />
                ),
              };
        })
      : [];

  return (
    <div
      data-anchor={`setting-${props.setting.id}`}
      data-owner={marks().at(-1)?.code}
      {...hold}
      data-focused={focused() ? '' : undefined}
      class="relative flex items-center"
      style={{
        height: `${ROW_H}px`,
        'padding-right': `${ROW_INSET.right}px`,
        ...(props.flush ? CELL(focused()) : {}),
        ...(!focused() && marks().length
          ? {
              'background-color':
                'color-mix(in srgb, ' + marks().at(-1)?.color + ' 13%, transparent)',
            }
          : {}),
      }}
    >
      <Show when={marks().length}>
        <span class="pointer-events-none absolute inset-y-[2px] left-0 flex gap-px">
          <For each={marks()} keyed={(m) => m.id}>
            {(m) => <i style={{ background: m().color, width: '3px' }} />}
          </For>
        </span>
      </Show>
      <div
        class="flex shrink-0 flex-col items-center justify-center self-stretch"
        style={{ width: `${ICON_COL}px` }}
        onClick={() => {
          if (props.setting.id === 'wb') {
            props.update({
              ...props.s,
              filmOnly: false,
              focus: { kind: 'setting', id: 'wb' },
              wbShift: {
                open: !props.s.wbShift.open,
                from: [props.s.recipe.shiftR, props.s.recipe.shiftB],
              },
            });
          } else focus();
        }}
      >
        <Show when={props.flush && props.setting.kind === 'choice' && changed()}>
          <span class="absolute top-[7px] left-[36px]">
            <EditedDot />
          </span>
        </Show>
        <Show when={props.first}>
          <RowIconView
            icon={props.setting.icon}
            color={focused() ? '#fff' : 'rgb(255 255 255 / 0.7)'}
          />
        </Show>
      </div>
      <Show
        when={props.setting.kind === 'slider' ? (props.setting as SliderSetting) : undefined}
        fallback={
          <Choice
            items={items}
            value={props.s.recipe[props.setting.id] ?? 0}
            width={width()}
            height={controlHeight}
            focused={focused()}
            changed={!props.flush && changed()}
            bare={props.flush}
            pick={pick}
            onFocus={focus}
          />
        }
      >
        {(slider) => (
          <Show
            when={props.stepped === 'slider'}
            fallback={
              <Dial
                value={props.s.recipe[slider().id] ?? 0}
                min={0}
                max={slider().steps.length - 1}
                step={1}
                zero={Math.max(0, slider().steps.indexOf(0))}
                format={(i) => fmtStep(slider().steps[i])}
                every={slider().labelEvery}
                width={width()}
                height={controlHeight}
                focused={focused()}
                changed={changed()}
                bare={props.flush}
                set={pick}
                onFocus={focus}
              />
            }
          >
            <Slider
              value={props.s.recipe[slider().id] ?? 0}
              min={0}
              max={slider().steps.length - 1}
              step={1}
              zero={Math.max(0, slider().steps.indexOf(0))}
              format={(i) => fmtStep(slider().steps[i])}
              every={slider().labelEvery}
              width={width()}
              height={controlHeight}
              focused={focused()}
              changed={changed()}
              bare={props.flush}
              set={pick}
              onFocus={focus}
            />
          </Show>
        )}
      </Show>
      {/* WB SHIFT at the row's right end: red over blue, dim until the balance is shifted. */}
      <Show when={isWb}>
        <button
          type="button"
          class="flex shrink-0 flex-col items-end justify-center gap-[5px] self-stretch pr-[6px] tabular-nums"
          style={{
            width: `${SHIFT_READOUT}px`,
            color: `rgb(255 255 255 / ${wbShifted() ? 0.92 : 0.38})`,
          }}
          onClick={() =>
            props.update({
              ...props.s,
              filmOnly: false,
              focus: { kind: 'setting', id: 'wb' },
              wbShift: { open: true, from: [props.s.recipe.shiftR, props.s.recipe.shiftB] },
            })
          }
        >
          <span class={`font-medium ${FINE}`}>R {signed(props.s.recipe.shiftR)}</span>
          <span class={`font-medium ${FINE}`}>B {signed(props.s.recipe.shiftB)}</span>
        </button>
      </Show>
    </div>
  );
}

/** EXPOSURE, in thirds of a stop from none, as a brightness. */
const exposureFilter = (recipe: Record<string, number>) => {
  const at = recipe.exposure;
  if (at === undefined) return undefined;
  const thirds = at - EXPOSURE_STEPS.indexOf(0);
  return thirds ? `brightness(${2 ** ((thirds / 3) * 0.6)})` : undefined;
};

/** CROP's rows, acting on the crop of the version being edited. */
interface CropControls {
  /** The shape, as an index of ASPECTS. */
  aspect: number;
  /** Straightening, in degrees. */
  angle: number;
  /** Anything is cropped, turned or straightened. */
  cropped: boolean;
  setAspect: (index: number) => void;
  setAngle: (degrees: number) => void;
  turn: (by: 1 | -1) => void;
  mirror: () => void;
  /** POSITION or SIZE: the crop's rectangle over the whole frame, the pad
   * moving it or, with `size`, resizing it. */
  edit: (size: boolean) => void;
  reset: () => void;
  /** The framing guideline, as an index of GUIDES. */
  guide: number;
  setGuide: (index: number) => void;
}

/** CROP's rows on the editor's state; each value is read as it is drawn. */
function cropControls(s: () => UnifiedState, update: (s: UnifiedState) => void): CropControls {
  const crop = () => s().shotCrop ?? FULL_CROP;
  const set = (shotCrop: Crop) => update({ ...s(), shotCrop });
  return {
    get aspect() {
      return aspectIndex(crop());
    },
    get angle() {
      return crop().angle;
    },
    get cropped() {
      return !isFullFrame(crop());
    },
    setAspect: (i) =>
      set(withAspect(crop(), ASPECTS[Math.max(0, Math.min(ASPECTS.length - 1, i))].id)),
    setAngle: (degrees) => set(straightened(crop(), degrees)),
    turn: (by) => set(turned(crop(), by)),
    mirror: () => set({ ...crop(), flip: !crop().flip }),
    edit: (size) => update({ ...s(), cropAdjust: size ? 'size' : 'move' }),
    reset: () => set(FULL_CROP),
    get guide() {
      return cropGuideOf(s());
    },
    setGuide: (i) => update({ ...s(), cropGuide: Math.max(0, Math.min(GUIDES.length - 1, i)) }),
  };
}

/** CUSTOM SETTINGS' rows act for a shot opened from playback through its
 * editor, which asks before anything changes. */
export interface CustomControls {
  /** Each custom setting saved on the camera, by its slot. */
  saved: readonly SavedRecipe[];
  /** Asks, then applies the slot's film and recipe to the frame. */
  apply: (slot: CustomSlot) => void;
  /** SAVE TO C…: chooses a slot, asks, then saves the frame's settings in it. */
  saveTo: () => void;
  /** COPY FROM FRAME…: chooses a frame and copies its film and recipe. */
  copyFrame: () => void;
  /** COPY FROM the frame copied last. */
  copyLast: () => void;
}

/** CUSTOM SETTINGS' rows on the editor's state, for a shot opened from playback. */
function stateCustomControls(
  s: () => UnifiedState,
  update: (s: UnifiedState) => void,
): CustomControls {
  return {
    get saved() {
      return stateSavedRecipes(s());
    },
    apply: (slot) => update({ ...s(), ask: { kind: 'apply', slot, at: 1 } }),
    saveTo: () =>
      update({
        ...s(),
        picker: { kind: 'save-to', at: Math.max(0, CUSTOM_SLOTS.indexOf(s().slot as CustomSlot)) },
      }),
    copyFrame: () => update({ ...s(), picker: { kind: 'copy-frame', at: s().copiedFrom ?? 0 } }),
    copyLast: () => {
      const from = s().copiedFrom;
      if (from !== undefined) update(copyFromSource(s(), from));
    },
  };
}

/** ANGLE's value beside its scale: room for "−44.5°". */
const ANGLE_READOUT = 76;
export const angleName = (v: number) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${Math.abs(v)}°`;

/** The variants row's + NEW VARIANT, at its right. */
const NEW_VARIANT_W = 128;

/** POSITION and SIZE's keys, as the legend along the screen's foot names them. */
function cropAdjustLegend(s: UnifiedState): Legend {
  const free = ASPECTS.find((a) => a.id === s.shotCrop?.aspect)?.ratio === null;
  if (s.cropAdjust === 'size')
    return [
      { cap: 'up-down', label: 'HEIGHT' },
      { cap: 'left-right', label: 'WIDTH' },
      { cap: 'ok', label: 'MOVE' },
      { cap: 'back', label: 'DONE' },
    ];
  return [
    { cap: 'up-down', label: 'MOVE' },
    { cap: 'rear', label: free ? 'WIDTH' : 'SIZE' },
    { cap: 'front', label: free ? 'HEIGHT' : 'ANGLE' },
    { cap: 'ok', label: 'RESIZE' },
    { cap: 'back', label: 'DONE' },
  ];
}

/* ---- Main Unified Editor --------------------------------------------------------- */

export function UnifiedEditor(props: {
  layers?: EditorLayers;
  s: UnifiedState;
  set: (s: UnifiedState) => void;
  flushRows?: boolean;
  stepped?: 'slider' | 'tape';
  panelHidden?: boolean;
  previewZoom?: number;
  previewPan?: readonly [number, number];
  onPreviewViewport?: (zoom: number, pan: [number, number]) => void;
  onCreateJpeg?: (frame: RawFrame) => void;
  onCreateBatch?: (frames: RawFrame[], label: string) => void;
  onSelectVersion?: (index: number) => void;
  onNewVersion?: () => void;
  /** PLAY when the editor was opened from playback: back to it. */
  leave?: () => void;
  /** Drawn over the picture, under its caption. */
  over?: JSX.Element;
  /** CUSTOM SETTINGS' rows, for a shot opened from playback. */
  custom?: CustomControls;
}) {
  const s = () => props.s;
  const screen = useScreen();
  /** A compare split's place on the screen. */
  const splitScreenX = (split: number) => splitAt(previewView(), split);
  const update = (next: UnifiedState) => props.set(next);
  /** CUSTOM SETTINGS' rows: the host's, or for a shot opened from playback the
   * editor's own on its state. */
  const custom = (): CustomControls | undefined =>
    props.custom ?? (s().versioned ? stateCustomControls(s, update) : undefined);
  /** The custom setting saved in a slot. */
  const customOf = (slot: CustomSlot) => custom()?.saved.find((r) => r.slot === slot);
  /** CROP has the focus: the picture shows the whole frame and the crop. */
  const cropShown = () => {
    const f = s().focus;
    return (
      !s().picker &&
      ((f.kind === 'raw' && isCropItem(f.item)) || (f.kind === 'header' && f.section === 'crop'))
    );
  };
  /** CROP's rows, while the version being edited has a crop. */
  const controls = cropControls(s, update);
  const crop = () => (s().shotCrop ? controls : undefined);
  const flush = () => isFlush(props.flushRows);
  const stepped = () => props.stepped ?? designLook().stepped;
  const rowWidth = () => rowWidthFor(flush(), layout().column);
  const controlWidth = () => controlWidthFor(flush(), layout().column);
  const rawList = () => stateRaws(s());
  const pickedRaws = () => rawList().filter((r) => r.picked);
  const showPickedBatch = () => pickedRaws().length > 0 && pickedRaws().length < rawList().length;
  const showRawStrip = () =>
    s().mode === 'raw' && rawList().length > 1 && !s().picker && !s().wbShift.open;
  const histogram = useHistogram(() => shotOf(s()));

  let scroller: HTMLDivElement | undefined;
  const sectionRefs: Partial<Record<RailId, HTMLElement>> = {};

  const scrollToSection = (id: RailId, smooth: boolean) => {
    const el = sectionRefs[id];
    if (scroller && el && typeof scroller.scrollTo === 'function')
      scroller.scrollTo({
        top: Math.max(0, el.offsetTop - 6),
        behavior: smooth ? 'smooth' : 'auto',
      });
  };

  /* A screen that opens on a section starts there. After that only a new target scrolls:
     the state carries its last target along through every later change. */
  let scrolledTo: RailId | undefined;
  onSettled(() => {
    scrolledTo = untrack(() => props.s.scrollTo);
    if (scrolledTo) scrollToSection(scrolledTo, false);
  });

  createEffect(
    () => s().scrollTo,
    (target) => {
      if (target && target !== scrolledTo) scrollToSection(target, true);
      scrolledTo = target;
    },
  );

  /* The column follows the focus: whatever takes it is scrolled into view, by the least
     that shows it. */
  createEffect(
    () => JSON.stringify(s().focus),
    () => {
      requestAnimationFrame(() => {
        const target = scroller?.querySelector<HTMLElement>('[data-focused]');
        if (!scroller || !target) return;
        const view = scroller.getBoundingClientRect();
        const box = target.getBoundingClientRect();
        const scale = scroller.offsetHeight / view.height;
        const top = (box.top - view.top) * scale + scroller.scrollTop;
        reveal(scroller, top, top + box.height * scale, 34, true);
      });
    },
  );

  const toggleSection = (sec: TopSection) => {
    if (sec === 'recipe' && props.layers) {
      update(
        s().collapsed.recipe
          ? enterSection(s(), 'recipe')
          : {
              ...s(),
              collapsed: { ...s().collapsed, recipe: true },
              focus: { kind: 'header', section: 'recipe' },
            },
      );
      return;
    }
    update({
      ...s(),
      collapsed: { ...s().collapsed, [sec]: !s().collapsed[sec] },
    });
  };
  /** The sections shown, in order. */
  const sections = (): TopSection[] => [
    ...(s().mode === 'raw' ? (['raw'] as const) : []),
    ...(s().mode === 'raw' && s().shotCrop ? (['crop'] as const) : []),
    'recipe',
    'film',
    ...SETTING_GROUPS,
  ];
  /** An open section's rows end with space before the next heading. */
  const OPEN_GAP = 16;
  const sectionEnd = (sec: TopSection) => ({
    'padding-bottom': s().collapsed[sec] ? undefined : `${OPEN_GAP}px`,
    transition: 'padding-bottom 200ms cubic-bezier(0.2, 0.8, 0.2, 1)',
  });
  /** A heading right after a closed section: a line between the two headings. */
  const divided = (sec: TopSection) => {
    const list = sections();
    const before = list[list.indexOf(sec) - 1];
    return before !== undefined && s().collapsed[before];
  };

  /* While a list is open the screen shows the choice under its cursor, applied: the
     curve of the film a tool would copy, the recipe a slot would open, a setting's
     value. OK keeps it and BACK puts back what was there. */
  const shown = (): { film: Film; recipe: UnifiedState['recipe'] } => {
    const p = s().picker;
    if (p?.kind === 'copy') return { film: copyChoice(s().film, p.tool, p.at), recipe: s().recipe };
    if (p?.kind === 'setting-list')
      return { film: s().film, recipe: { ...s().recipe, [p.settingId]: p.at } };
    if (p?.kind === 'open-recipe') {
      const chosen = stateSavedRecipes(s())[p.at];
      const entry = chosen && s().films.find((f) => f.id === chosen.filmId);
      if (chosen && entry) return { film: entry.film, recipe: chosen.recipe };
    }
    /* A frame's custom setting row shows that setting on the picture, at the
       frame's own EXPOSURE. */
    const f = s().focus;
    if (!p && f.kind === 'recipe' && isCustomSlot(f.item)) {
      const chosen = customOf(f.item);
      const entry = chosen && s().films.find((e) => e.id === chosen.filmId);
      if (chosen && entry)
        return { film: entry.film, recipe: { ...chosen.recipe, exposure: s().recipe.exposure } };
    }
    return { film: s().film, recipe: s().recipe };
  };

  /* The film strip's cells, rebuilt only when the list of films changes. */
  const films = createMemo(() => s().films);
  const filmItems = createMemo(() =>
    films().map((entry): ChoiceItem => {
      const src = entry.stockIcon !== undefined ? stockArtwork(entry.stockIcon) : undefined;
      const label = entry.icon.startsWith('text:')
        ? entry.icon.slice(5)
        : entry.short.replace(/\s+/g, '').slice(0, 3).toUpperCase();
      return {
        name: entry.name,
        art: (ink) =>
          src !== undefined ? (
            <Artwork
              src={src}
              class="h-[24px] w-[40px]"
              color={ink()}
              fallback={<Monogram text={label} size={26} color={ink()} />}
            />
          ) : (
            <Monogram text={label} size={26} color={ink()} />
          ),
      };
    }),
  );

  const activeFilm = () => activeFilmEntry(s());
  const dirtyFilm = () => isFilmDirty(s());
  const filmHold = settingHold(
    () => props.layers,
    () => 'film',
  );
  const dirtyRecipe = () =>
    props.layers
      ? props.layers.active.some(
          (m) => m.dirty && (!props.layers?.solo || m.code === props.layers.solo),
        )
      : isRecipeDirty(s());

  const activeVersionObj = () =>
    s().versioned && s().versions?.length
      ? s().versions![Math.max(0, Math.min(s().versions!.length - 1, s().activeVersion ?? 0))]
      : undefined;

  const compareTarget = ():
    | { film: Film; recipe: UnifiedState['recipe']; split: number }
    | undefined => {
    const c = s().compare;
    if (!c) return undefined;
    if (c.b === 'opened') {
      if (props.layers?.comparison) return { ...props.layers.comparison, split: c.split };
      if (s().versioned && s().versions?.[0]) {
        const asShot = s().versions![0];
        return { film: asShot.film, recipe: asShot.recipe, split: c.split };
      }
      const savedEntry = s().films.find((f) => f.id === s().savedFilmId) ?? activeFilm();
      return { film: savedEntry.film, recipe: s().savedRecipe, split: c.split };
    }
    return { film: baseFilm(c.b), recipe: s().recipe, split: c.split };
  };

  const focusedSetting = (): RecipeSetting | undefined => {
    const f = s().focus;
    return f.kind === 'setting' ? RECIPE_SETTINGS.find((r) => r.id === f.id) : undefined;
  };

  const RAIL_SECTION_NAMES: Record<RailId, string> = {
    raw: s().frame ? 'THIS FRAME AND VARIANTS' : 'RAW CONVERSION',
    crop: 'CROP',
    recipe: 'CUSTOM SETTINGS',
    film: 'FILM SIMULATION',
    curve: 'TONE CURVE',
    chroma: 'CHROMA',
    mix: 'COLOR MIX',
    luma: 'LUMA SAT',
    light: 'LIGHT',
    color: 'COLOR',
    detail: 'DETAIL',
    effects: 'EFFECTS',
  };

  /* The caption names the control the focus is on. */
  const hudTitle = (): string | undefined => {
    const f = s().focus;
    switch (f.kind) {
      case 'rail':
        return s().frame ? undefined : RAIL_SECTION_NAMES[f.id];
      case 'header':
        return s().frame ? undefined : RAIL_SECTION_NAMES[f.section];
      case 'raw':
        if (f.item === 'guide') return 'FRAMING GUIDELINE';
        if (s().frame) return undefined;
        return f.item === 'version'
          ? 'RAW VARIANTS'
          : s().versioned
            ? 'RAW VARIANTS'
            : 'RAW CONVERSION';
      case 'setting':
        return focusedSetting()?.name;
      case 'recipe':
        return s().layerRows?.find((r) => r.item === f.item)?.label ?? 'CUSTOM SETTINGS';
      case 'film-tiles':
      case 'film-action':
        return 'FILM SIMULATION';
      case 'film-tool-header':
        return FILM_TOOL_NAMES[f.tool];
      case 'film-curve':
        return FILM_TOOL_NAMES.curve;
      case 'film-luma':
        return FILM_TOOL_NAMES.luma;
      case 'film-chroma':
        return f.row === 3 ? FILM_TOOL_NAMES.chroma : CHROMA_SCALES[f.row].name;
      case 'film-mix':
        return f.row === 0 || f.row === 1
          ? mixScales(s().primary)[f.row].name
          : FILM_TOOL_NAMES.mix;
      default:
        return undefined;
    }
  };

  /* The caption spells out a value only where the row does not: artwork (a film, a white
     balance), the tape among its neighbors, or what a tool's control acts on. */
  const hudValue = (): string | undefined => {
    const f = s().focus;
    switch (f.kind) {
      case 'rail':
        return 'OK / ▶ TO ENTER';
      case 'raw':
        if (f.item === 'version') {
          const av = activeVersionObj();
          if (!av || (s().activeVersion ?? 0) === 0) return 'ORIGINAL · OK FOR NEW';
          return `${activeFilm().name} (${av.label})`;
        }
        if (f.item === 'guide') return s().shotCrop ? GUIDES[cropGuideOf(s())].name : undefined;
        return activeRawFrame(s()).name;
      case 'setting': {
        const setting = focusedSetting();
        if (!setting) return undefined;
        if (setting.kind === 'slider' && stepped() === 'slider') return undefined;
        return settingValueName(setting, shown().recipe);
      }
      case 'recipe':
        if (typeof f.item === 'number') {
          const m = props.layers?.active[f.item];
          return m ? [m.code, m.recipe].join(' ') : undefined;
        }
        if (s().layerRows) return undefined;
        if (isCustomSlot(f.item)) return customOf(f.item)?.name;
        return s().frame ? undefined : s().recipeName;
      case 'film-tiles':
      case 'film-action':
        return activeFilm().name;
      case 'film-tool-header': {
        const source = groupSource(s().film, f.tool);
        return source === undefined ? 'CUSTOM' : BASES[source].name;
      }
      case 'film-curve':
        return { all: 'ALL CHANNELS', r: 'RED', g: 'GREEN', b: 'BLUE' }[s().curveChannel];
      case 'film-luma':
        return s().inside ? BAND_NAMES[s().band] : undefined;
      case 'film-chroma':
        return f.row === 3 ? 'NUMBERS' : undefined;
      case 'film-mix':
        return f.row === 'numbers' ? 'NUMBERS' : MIX[s().primary].name;
      default:
        return undefined;
    }
  };
  const contributors = () => {
    const f = s().focus;
    return props.layers?.rows[f.kind === 'setting' ? f.id : isInFilmArea(f) ? 'film' : ''] ?? [];
  };
  const hudEdited = () => {
    const f = s().focus;
    if (f.kind === 'recipe')
      return typeof f.item === 'number'
        ? props.layers?.active[f.item]?.dirty
        : !s().frame && dirtyRecipe();
    return (f.kind === 'film-tiles' || f.kind === 'film-action') && dirtyFilm();
  };

  /* What OK does where the focus is, for the legend at the picture's bottom right. */
  const okLabel = (): string | undefined => {
    const f = s().focus;
    switch (f.kind) {
      case 'rail':
        return 'SELECT';
      case 'header':
        return s().collapsed[f.section] ? 'EXPAND' : 'COLLAPSE';
      case 'raw':
        if (typeof f.item === 'number') return 'LIST';
        return {
          version: 'NEW VARIANT',
          newVersion: 'NEW VARIANT',
          createAll: 'APPLY ALL',
          createPicked: 'APPLY PICKED',
          strip: undefined,
          reflect: s().frame ? 'REVERT' : 'REFLECT',
          create: s().frame ? 'SAVE' : 'CREATE',
          aspect: undefined,
          angle: undefined,
          rotl: 'ROTATE',
          rotr: 'ROTATE',
          flip: 'MIRROR',
          position: 'EDIT',
          size: 'EDIT',
          uncrop: crop()?.cropped ? 'RESET' : undefined,
          guide: undefined,
        }[f.item];
      case 'film-tiles':
        return s().collapsed.film ? 'FILM TOOLS' : 'CLOSE TOOLS';
      case 'recipe':
        if (props.layers?.context === 'raw' && f.item === 'reset') return 'RESTORE';
        if (props.layers?.context === 'recipe' && f.item === 'move') return 'FAVORITES';
        if (typeof f.item === 'number') return 'SLOTS';
        if (f.item === 'stack') return props.layers?.solo ? 'SHOW STACK' : 'TURN OFF';
        if (f.item === 'combined') return 'SAVE AS NEW';
        if (f.item === 'quick') return 'OPEN';
        if (isCustomSlot(f.item)) return customOf(f.item) ? 'APPLY' : undefined;
        if (f.item === 'saveto' || f.item === 'copyframe') return 'LIST';
        if (f.item === 'copylast') return 'COPY';
        return {
          name: s().recipeProtected ? undefined : 'RENAME',
          author: 'EDIT',
          auto: 'LIST',
          move: 'LIST',
          protect: 'LIST',
          control: 'OPEN',
          save: dirtyRecipe() && !s().recipeProtected ? 'SAVE' : undefined,
          saveas: 'SAVE AS NEW',
          reset: dirtyRecipe() ? 'RESET' : undefined,
          open: 'OPEN',
          share: 'SHOW',
        }[f.item];
      case 'film-action':
        return {
          name: activeFilm().isCard ? 'RENAME' : undefined,
          author: activeFilm().isCard ? 'EDIT' : undefined,
          auto: 'LIST',
          update: dirtyFilm() && activeFilm().isCard ? 'SAVE' : undefined,
          saveas: 'SAVE AS NEW',
          reset: dirtyFilm() ? 'RESET' : undefined,
          share: 'SHOW',
        }[f.action];
      case 'film-tool-header':
        return 'COPY FROM';
      case 'film-curve':
        return s().inside ? (s().fullCurve ? 'SIDEBAR' : 'FULL SCREEN') : 'EDIT';
      case 'film-luma':
        return s().inside ? 'DONE' : 'EDIT';
      case 'film-chroma':
        return f.row === 3 ? 'NUMBERS' : 'ENTER VALUE';
      case 'film-mix':
        return f.row === 'numbers' ? 'NUMBERS' : f.row === 'chips' ? undefined : 'ENTER VALUE';
      case 'setting':
        return focusedSetting()?.kind === 'choice' ? 'LIST' : undefined;
      default:
        return undefined;
    }
  };

  const isHeadingFocused = (section: TopSection) => {
    const f = s().focus;
    return f.kind === 'header' && f.section === section;
  };
  const isRailFocused = (id: RailId) => {
    const f = s().focus;
    return f.kind === 'rail' && f.id === id;
  };
  const isRawFocused = (item: RawItem) => {
    const f = s().focus;
    return f.kind === 'raw' && f.item === item;
  };
  const focusRaw = (item: RawItem) => update({ ...s(), focus: { kind: 'raw', item } });
  /** One of CROP's rows. */
  const cropCell = (item: CropItem, crop: CropControls) => {
    const focused = () => isRawFocused(item);
    const rowStyle = () => ({ ...CELL(focused()), 'grid-column': 'span 6' });
    switch (item) {
      case 'aspect':
        return (
          <div
            class="flex items-center"
            data-anchor="crop-aspect"
            data-focused={focused() ? '' : undefined}
            style={{ ...rowStyle(), height: `${ROW_H}px`, 'padding-right': `${ROW_INSET.right}px` }}
            onClick={() => focusRaw('aspect')}
          >
            <div
              class="flex shrink-0 items-center justify-center self-stretch"
              style={{ width: `${ICON_COL}px` }}
            >
              <RowIconView
                icon={{ mod: 'aspect_ratio' }}
                color={focused() ? '#fff' : 'rgb(255 255 255 / 0.7)'}
              />
            </div>
            <Choice
              items={ASPECTS.map((a) => a.name)}
              value={crop.aspect}
              width={controlWidth()}
              height={ROW_H - ROW_INSET.top - ROW_INSET.bottom}
              focused={focused()}
              changed={false}
              bare
              pick={(i) => {
                focusRaw('aspect');
                crop.setAspect(i);
              }}
              onFocus={() => focusRaw('aspect')}
            />
          </div>
        );
      case 'guide':
        return (
          <div
            class="flex items-center"
            data-anchor="crop-guide"
            data-focused={focused() ? '' : undefined}
            style={{ ...rowStyle(), height: `${ROW_H}px`, 'padding-right': `${ROW_INSET.right}px` }}
            onClick={() => focusRaw('guide')}
          >
            <div
              class="flex shrink-0 items-center justify-center self-stretch"
              style={{ width: `${ICON_COL}px` }}
            >
              <RowIconView
                icon={{ mod: 'framing_guideline' }}
                color={focused() ? '#fff' : 'rgb(255 255 255 / 0.7)'}
              />
            </div>
            <Choice
              items={GUIDES.map((g) => ({
                name: g.name,
                art: (ink: () => string) => <GuideArt id={g.id} ink={ink()} />,
              }))}
              value={crop.guide}
              width={controlWidth()}
              height={ROW_H - ROW_INSET.top - ROW_INSET.bottom}
              focused={focused()}
              changed={false}
              bare
              pick={(i) => {
                focusRaw('guide');
                crop.setGuide(i);
              }}
              onFocus={() => focusRaw('guide')}
            />
          </div>
        );
      case 'angle':
        return (
          <div
            class="flex items-center"
            data-anchor="crop-angle"
            data-focused={focused() ? '' : undefined}
            style={{ ...rowStyle(), height: `${ROW_H}px`, 'padding-right': `${ROW_INSET.right}px` }}
            onClick={() => focusRaw('angle')}
          >
            <div
              class="flex shrink-0 items-center justify-center self-stretch"
              style={{ width: `${ICON_COL}px` }}
            >
              <RailIcon
                id="angle"
                color={focused() ? '#fff' : 'rgb(255 255 255 / 0.7)'}
                size={26}
              />
            </div>
            <Dial
              value={crop.angle}
              min={-ANGLE_MAX}
              max={ANGLE_MAX}
              step={ANGLE_STEP}
              format={angleName}
              readout={ANGLE_READOUT}
              width={controlWidth()}
              height={ROW_H - ROW_INSET.top - ROW_INSET.bottom}
              focused={focused()}
              changed={crop.angle !== 0}
              bare
              set={crop.setAngle}
              onFocus={() => focusRaw('angle')}
            />
          </div>
        );
      case 'rotl':
      case 'flip':
      case 'rotr': {
        const name = { rotl: 'ROTATE LEFT', flip: 'MIRROR', rotr: 'ROTATE RIGHT' }[item];
        return (
          <button
            type="button"
            aria-label={name}
            data-anchor={`crop-${item}`}
            data-focused={focused() ? '' : undefined}
            class="flex h-[46px] items-center justify-center"
            style={{ ...CELL(focused()), 'grid-column': 'span 2' }}
            onClick={() => {
              focusRaw(item);
              if (item === 'flip') crop.mirror();
              else crop.turn(item === 'rotl' ? -1 : 1);
            }}
          >
            <RailIcon id={item} color="rgb(255 255 255 / 0.9)" size={26} />
          </button>
        );
      }
      case 'position':
      case 'size':
        return (
          <MenuTile
            value={item === 'position' ? 'POSITION' : 'SIZE'}
            opens
            focused={focused()}
            anchor={`crop-${item}`}
            run={() => {
              focusRaw(item);
              crop.edit(item === 'size');
            }}
          />
        );
      case 'uncrop':
        return (
          <MenuTile
            value="RESET CROP"
            idle={!crop.cropped}
            focused={focused()}
            anchor="crop-reset"
            run={() => {
              focusRaw('uncrop');
              crop.reset();
            }}
          />
        );
    }
  };
  const versionLabel = (index: number) => versionName(s(), index);
  /** The versions, ◀▶ to choose one. */
  const versionRow = () => (
    <div
      data-focused={isRawFocused('version') ? '' : undefined}
      data-anchor="raw-version"
      class="relative col-span-2 flex items-center"
      style={{
        height: `${ROW_H}px`,
        'padding-right': `${ROW_INSET.right}px`,
        ...(flush() ? CELL(isRawFocused('version')) : {}),
      }}
    >
      <div
        class="flex shrink-0 items-center justify-center self-stretch"
        style={{ width: `${ICON_COL}px` }}
        onClick={() => update({ ...s(), focus: { kind: 'raw', item: 'version' } })}
      >
        <VariantsRowIcon color={isRawFocused('version') ? '#fff' : 'rgb(255 255 255 / 0.72)'} />
      </div>
      <Choice
        items={(s().versions ?? []).map((_, i) => versionLabel(i))}
        value={s().activeVersion ?? 0}
        width={controlWidth() - (s().frame ? NEW_VARIANT_W : 0)}
        height={ROW_H - ROW_INSET.top - ROW_INSET.bottom}
        focused={isRawFocused('version')}
        changed={!flush() && (s().activeVersion ?? 0) > 0}
        bare={flush()}
        pick={(idx) => props.onSelectVersion?.(idx)}
        onFocus={() => update({ ...s(), focus: { kind: 'raw', item: 'version' } })}
      />
      <Show when={s().frame}>
        <button
          type="button"
          data-anchor="raw-new"
          class="ml-auto shrink-0 text-[15px] leading-none font-semibold tracking-[0.03em] whitespace-nowrap"
          style={{
            width: `${NEW_VARIANT_W}px`,
            'text-align': 'right',
            color: isRawFocused('version') ? '#fff' : 'rgb(255 255 255 / 0.72)',
          }}
          onClick={() => {
            update({ ...s(), focus: { kind: 'raw', item: 'version' } });
            props.onNewVersion?.();
          }}
        >
          + NEW VARIANT
        </button>
      </Show>
    </div>
  );
  /** One of RAW CONVERSION's rows, or THIS FRAME's. THIS FRAME's actions
   * take a whole row. */
  const rawCell = (item: RawItem) => {
    if (isCropItem(item)) {
      const controls = crop();
      return controls ? cropCell(item, controls) : null;
    }
    if (typeof item === 'number') {
      const o = RAW_OPTIONS[item];
      return (
        <MenuTile
          label={o.short}
          value={o.values[s().raw[item] ?? 0]}
          edited={(s().raw[item] ?? 0) !== RAW_DEFAULT[item]}
          focused={isRawFocused(item)}
          anchor={`raw-${item}`}
          opens
          run={() =>
            update({
              ...s(),
              focus: { kind: 'raw', item },
              picker: { kind: 'raw-option', index: item, at: s().raw[item] ?? 0 },
            })
          }
        />
      );
    }
    if (item === 'reflect')
      return (
        <MenuTile
          value={s().frame ? 'REVERT TO AS SHOT' : 'REFLECT COND.'}
          wide={!!s().frame}
          focused={isRawFocused('reflect')}
          anchor="raw-reflect"
          run={() => {
            const at = { ...s(), focus: { kind: 'raw', item: 'reflect' } as const };
            update(s().frame ? revertToAsShot(at) : requestReflectShootingCond(at));
          }}
        />
      );
    if (item === 'version') return versionRow();
    if (item === 'newVersion')
      return (
        <MenuTile
          value="+ NEW VARIANT"
          wide
          focused={isRawFocused('newVersion')}
          anchor="raw-new"
          run={() => {
            update({ ...s(), focus: { kind: 'raw', item: 'newVersion' } });
            props.onNewVersion?.();
          }}
        />
      );
    if (item === 'create')
      return (
        <MenuTile
          value={s().created === s().crop ? 'CREATED' : 'CREATE JPEG'}
          focused={isRawFocused('create')}
          anchor="raw-create"
          accent={s().created === s().crop && !isRawFocused('create')}
          run={() =>
            update({
              ...s(),
              created: s().crop,
              focus: { kind: 'raw', item: 'create' },
            })
          }
        />
      );
    return null;
  };
  const focusedLayer = () => {
    const f = s().focus;
    return f.kind === 'recipe' && typeof f.item === 'number' ? f.item : undefined;
  };
  const isRecipeFocused = (item: RecipeItem) => {
    const f = s().focus;
    return f.kind === 'recipe' && f.item === item;
  };
  /* A tap on a file row does what OK does there. */
  const runRecipe = (item: RecipeItem) => {
    if (props.layers) update({ ...s(), focus: { kind: 'recipe', item }, scrollTo: undefined });
    if (!props.layers?.action(item))
      update(press({ ...s(), focus: { kind: 'recipe', item } }, 'ok'));
  };
  const isFilmActionFocused = (action: FilmFileItem) => {
    const f = s().focus;
    return f.kind === 'film-action' && f.action === action;
  };
  const isToolHeaderFocused = (tool: FilmTool) => {
    const f = s().focus;
    return f.kind === 'film-tool-header' && f.tool === tool;
  };
  const isCurveFocused = () => s().focus.kind === 'film-curve';
  const isLumaFocused = () => s().focus.kind === 'film-luma';
  const isChromaFocused = (row: 0 | 1 | 2 | 3) => {
    const f = s().focus;
    return f.kind === 'film-chroma' && f.row === row;
  };
  const isMixFocused = (row: 'chips' | 0 | 1 | 'numbers') => {
    const f = s().focus;
    return f.kind === 'film-mix' && f.row === row;
  };

  const toolFrame = (focused: boolean): JSX.CSSProperties => (focused ? TRACK(true) : {});

  const topSections = () => visibleTopSections(s());
  const railActive = (): RailId => {
    const f = s().focus;
    return f.kind === 'rail' ? f.id : sectionOfFocus(f);
  };

  const hideColumn = () => s().fullCurve || Boolean(s().keyboard) || Boolean(props.panelHidden);
  const topHudY = () => (showRawStrip() && !s().frame ? RAW_STRIP_BAND + 6 : 10);

  /* Touch pinch-to-zoom, double-tap zoom, wheel zoom, drag-to-pan, and A|B split drag on the preview pane */
  const [previewInteracting, setPreviewInteracting] = createSignal(false);
  const previewPtrs = new Map<number, { sx: number; sy: number }>();
  let dragKind: 'none' | 'split' | 'pan' | 'pinch' = 'none';
  let panStart: { sx: number; sy: number; pan: [number, number]; scale: number } | null = null;
  let pinchStart: {
    dist: number;
    zoom: number;
    photoX: number;
    photoY: number;
  } | null = null;
  let lastPreviewTap: { t: number; sx: number; sy: number } | null = null;
  let pointerMoved = false;

  /** Where the picture and the tools go; the picture takes the screen while
   * the column is hidden. */
  /** While the crop is shown on a tall screen, the picture holds the chips
   * below the photo. */
  const layout = () =>
    editorLayout(screen(), hideColumn(), cropShown() && !s().cropAdjust ? LEGEND_BAND : 0);
  /** The picture in view, where touches zoom, pan and move the split. */
  const previewView = () => layout().view;
  /** Where a fly-out from the column starts: beside it, or at the right
   * edge over it when stacked. */
  const flyOutLeft = () => (layout().stacked ? screen().w : PICTURE_LEFT);
  /** The middle of the view, where a zoomed photo centers. */
  const viewMiddle = () => {
    const v = editorLayout(screen(), Boolean(props.panelHidden)).view;
    return { x: v.x + v.w / 2, y: v.y + v.h / 2 };
  };
  const toPreviewScreenXY = (
    e: { clientX: number; clientY: number },
    el: HTMLElement,
  ): { sx: number; sy: number } => {
    const box = el.getBoundingClientRect();
    const v = previewView();
    return {
      sx: v.x + ((e.clientX - box.left) / Math.max(1, box.width)) * v.w,
      sy: v.y + ((e.clientY - box.top) / Math.max(1, box.height)) * v.h,
    };
  };

  const setViewport = (nextZoom: number, nextPan: readonly [number, number]) => {
    const z = nextZoom <= 1.02 ? 1 : Math.min(6, Math.round(nextZoom * 100) / 100);
    const clamped = clampPreviewPan(screen(), nextPan, z, Boolean(props.panelHidden));
    props.onPreviewViewport?.(z, clamped);
  };

  /** The picture's placement now: its scale and offset on the screen. */
  const currentPlacement = () =>
    previewTransformMetrics(
      screen(),
      props.previewZoom ?? 1,
      props.previewPan ?? [0.5, 0.5],
      Boolean(props.panelHidden),
    );

  const zoomAtPoint = (nextZoom: number, sx: number, sy: number) => {
    if (!props.onPreviewViewport) return;
    if (nextZoom <= 1.02) {
      setViewport(1, [0.5, 0.5]);
      return;
    }
    const z = Math.min(6, nextZoom);
    const cur = currentPlacement();
    const px = Math.max(0, Math.min(1, (sx - cur.tx) / (PHOTO_W * cur.scale)));
    const py = Math.max(0, Math.min(1, (sy - cur.ty) / (PHOTO_H * cur.scale)));
    const scale2 = photoPlacement(screen(), Boolean(props.panelHidden)).scale * z;
    const mid = viewMiddle();
    const tx2 = sx - px * PHOTO_W * scale2;
    const ty2 = sy - py * PHOTO_H * scale2;
    const cx2 = (mid.x - tx2) / (PHOTO_W * scale2);
    const cy2 = (mid.y - ty2) / (PHOTO_H * scale2);
    setViewport(z, [cx2, cy2]);
  };

  const beginPinch = () => {
    const pts = [...previewPtrs.values()];
    if (pts.length < 2) return;
    const [a, b] = pts;
    const dist = Math.max(12, Math.hypot(b.sx - a.sx, b.sy - a.sy));
    const midX = (a.sx + b.sx) / 2;
    const midY = (a.sy + b.sy) / 2;
    const curZoom = props.previewZoom ?? 1;
    const cur = currentPlacement();
    pinchStart = {
      dist,
      zoom: curZoom,
      photoX: Math.max(0, Math.min(1, (midX - cur.tx) / (PHOTO_W * cur.scale))),
      photoY: Math.max(0, Math.min(1, (midY - cur.ty) / (PHOTO_H * cur.scale))),
    };
    dragKind = 'pinch';
    pointerMoved = true;
    setPreviewInteracting(true);
  };

  const previewGestureEnabled = () =>
    Boolean(props.onPreviewViewport || s().compare) &&
    !s().fullCurve &&
    !s().keyboard &&
    !s().pad &&
    !s().picker &&
    !s().wbShift.open &&
    !s().qr &&
    !s().control &&
    !s().switchModal &&
    !s().reflectModal &&
    /* While CROP shows the frame, a touch on the picture moves or sizes it. */
    !(cropShown() && s().shotCrop);

  return (
    <div
      class="absolute inset-0"
      style={{
        '--m-accent': s().mode === 'raw' ? 'var(--color-play)' : undefined,
      }}
    >
      {/* The editor itself; a sheet pushes it back as the camera's menu does: smaller, a
          little lower and under a scrim. */}
      <div
        class="absolute inset-0"
        style={{
          transform:
            s().control && sheetPushesBack(screen())
              ? `translateY(${SHEET.drop * 100}%) scale(${SHEET.scale})`
              : 'none',
          transition: `transform ${SHEET.ms}ms ${SHEET.curve}`,
        }}
      >
        {/* Live developed picture; a shot's EXPOSURE brightens or darkens it
            all, as its versions are drawn. */}
        <div class="absolute inset-0" style={{ filter: exposureFilter(shown().recipe) }}>
          <Picture
            film={shown().film}
            recipe={shown().recipe}
            filmOnly={s().filmOnly}
            shot={shotOf(s())}
            previewZoom={props.previewZoom}
            previewPan={props.previewPan}
            interacting={previewInteracting()}
            panelHidden={props.panelHidden}
            compare={compareTarget()}
            crop={s().shotCrop}
          />
        </div>
        {/* While CROP has the focus, the whole frame and the crop over it. */}
        <Show when={cropShown() && !s().cropAdjust ? s().shotCrop : undefined}>
          {(shotCrop) => (
            <CropStage
              crop={shotCrop()}
              guide={GUIDES[cropGuideOf(s())].id}
              area={previewView()}
              foot={layout().stacked ? LEGEND_BAND : 0}
              film={shown().film}
              recipe={shown().recipe}
              filmOnly={s().filmOnly}
              shot={shotOf(s())}
              set={(c) => update({ ...s(), shotCrop: c })}
            />
          )}
        </Show>

        {/* Interactive touch/mouse zoom, pan & A|B split surface over the photo preview */}
        <Show when={previewGestureEnabled()}>
          <div
            data-preview-surface
            class="absolute touch-none"
            style={{
              left: `${previewView().x}px`,
              top: `${previewView().y}px`,
              width: `${previewView().w}px`,
              height: `${previewView().h}px`,
              cursor:
                (props.previewZoom ?? 1) > 1
                  ? previewInteracting()
                    ? 'grabbing'
                    : 'grab'
                  : s().compare
                    ? 'ew-resize'
                    : 'zoom-in',
            }}
            onPointerDown={(e) => {
              const pt = toPreviewScreenXY(e, e.currentTarget);
              e.currentTarget.setPointerCapture?.(e.pointerId);
              previewPtrs.set(e.pointerId, pt);
              if (previewPtrs.size >= 2 && props.onPreviewViewport) {
                beginPinch();
                return;
              }
              pointerMoved = false;
              const c = s().compare;
              if (c && Math.abs(pt.sx - splitScreenX(c.split)) <= 26) {
                dragKind = 'split';
                setPreviewInteracting(true);
                return;
              }
              if ((props.previewZoom ?? 1) > 1 && props.onPreviewViewport) {
                const cur = currentPlacement();
                dragKind = 'pan';
                panStart = { sx: pt.sx, sy: pt.sy, pan: [cur.cx, cur.cy], scale: cur.scale };
                setPreviewInteracting(true);
                return;
              }
              if (c) {
                dragKind = 'split';
                setPreviewInteracting(true);
              } else {
                dragKind = 'none';
              }
            }}
            onPointerMove={(e) => {
              if (!previewPtrs.has(e.pointerId)) return;
              const pt = toPreviewScreenXY(e, e.currentTarget);
              previewPtrs.set(e.pointerId, pt);
              if (dragKind === 'pinch' && previewPtrs.size >= 2 && pinchStart) {
                const [a, b] = [...previewPtrs.values()];
                const curDist = Math.max(12, Math.hypot(b.sx - a.sx, b.sy - a.sy));
                const midX = (a.sx + b.sx) / 2;
                const midY = (a.sy + b.sy) / 2;
                const nextZoom = Math.max(
                  1,
                  Math.min(6, pinchStart.zoom * (curDist / pinchStart.dist)),
                );
                if (nextZoom <= 1.02) {
                  setViewport(1, [0.5, 0.5]);
                } else {
                  const scale2 =
                    photoPlacement(screen(), Boolean(props.panelHidden)).scale * nextZoom;
                  const mid = viewMiddle();
                  const tx2 = midX - pinchStart.photoX * PHOTO_W * scale2;
                  const ty2 = midY - pinchStart.photoY * PHOTO_H * scale2;
                  setViewport(nextZoom, [
                    (mid.x - tx2) / (PHOTO_W * scale2),
                    (mid.y - ty2) / (PHOTO_H * scale2),
                  ]);
                }
                return;
              }
              if (dragKind === 'split') {
                const c = s().compare;
                if (!c) return;
                pointerMoved = true;
                const v = previewView();
                const x = Math.max(v.x + 20, Math.min(v.x + v.w - 20, pt.sx));
                update({
                  ...s(),
                  compare: { ...c, split: (x - v.x) / v.w },
                });
                return;
              }
              if (dragKind === 'pan' && panStart) {
                const dx = pt.sx - panStart.sx;
                const dy = pt.sy - panStart.sy;
                if (Math.hypot(dx, dy) > 4) pointerMoved = true;
                setViewport(props.previewZoom ?? 1, [
                  panStart.pan[0] - dx / (PHOTO_W * panStart.scale),
                  panStart.pan[1] - dy / (PHOTO_H * panStart.scale),
                ]);
              }
            }}
            onPointerUp={(e) => {
              const pt = toPreviewScreenXY(e, e.currentTarget);
              previewPtrs.delete(e.pointerId);
              if (previewPtrs.size >= 2) {
                beginPinch();
                return;
              }
              const wasSimpleTap = !pointerMoved && dragKind !== 'pinch' && dragKind !== 'split';
              dragKind = 'none';
              panStart = null;
              pinchStart = null;
              setPreviewInteracting(false);
              if (wasSimpleTap && props.onPreviewViewport) {
                const now = performance.now();
                if (
                  lastPreviewTap &&
                  now - lastPreviewTap.t < 320 &&
                  Math.hypot(pt.sx - lastPreviewTap.sx, pt.sy - lastPreviewTap.sy) < 34
                ) {
                  lastPreviewTap = null;
                  if ((props.previewZoom ?? 1) > 1.05) setViewport(1, [0.5, 0.5]);
                  else zoomAtPoint(2.5, pt.sx, pt.sy);
                } else {
                  lastPreviewTap = { t: now, sx: pt.sx, sy: pt.sy };
                }
              }
            }}
            onPointerCancel={(e) => {
              previewPtrs.delete(e.pointerId);
              if (previewPtrs.size === 0) {
                dragKind = 'none';
                panStart = null;
                pinchStart = null;
                setPreviewInteracting(false);
              }
            }}
            onWheel={(e) => {
              if (!props.onPreviewViewport) return;
              e.preventDefault();
              const pt = toPreviewScreenXY(e, e.currentTarget);
              const factor = Math.exp(-e.deltaY * 0.0025);
              zoomAtPoint((props.previewZoom ?? 1) * factor, pt.sx, pt.sy);
            }}
          />
        </Show>

        {/* Compare A | B split divider & pills */}
        <Show when={s().compare}>
          {(c) => {
            const bLabel = () =>
              c().b === 'opened'
                ? s().versioned
                  ? versionLabel(0)
                  : (props.layers?.comparison?.label ?? 'SAVED')
                : BASES[c().b as number].name;
            return (
              <>
                <div
                  class="pointer-events-none absolute w-[2.5px] -translate-x-1/2 bg-white"
                  style={{
                    left: `${splitScreenX(c().split)}px`,
                    top: `${previewView().y}px`,
                    height: `${previewView().h}px`,
                    'box-shadow': '0 0 6px rgb(0 0 0 / 0.65)',
                  }}
                />
                <div
                  class="pointer-events-none absolute flex size-[34px] -translate-x-1/2 items-center justify-center rounded-full bg-white text-[18px] font-semibold text-black"
                  style={{
                    left: `${splitScreenX(c().split)}px`,
                    top: `${previewView().y + previewView().h / 2 - 20}px`,
                    'box-shadow': '0 2px 8px rgb(0 0 0 / 0.5)',
                  }}
                >
                  ⇆
                </div>
                <div
                  class="absolute"
                  style={{
                    left: `${previewView().x + (props.panelHidden ? 14 : 10)}px`,
                    top: `${topHudY()}px`,
                  }}
                >
                  <KeyHint
                    glyph="A"
                    label={
                      props.layers
                        ? props.layers.solo || 'STACK'
                        : s().frame
                          ? ''
                          : s().slot || s().recipeName
                    }
                  />
                </div>
                <div
                  class="absolute right-[10px]"
                  data-anchor="compare"
                  style={{ top: `${topHudY()}px` }}
                >
                  <KeyHint
                    glyph="B"
                    label={bLabel()}
                    tap={() =>
                      update({
                        ...s(),
                        picker: {
                          kind: 'compare',
                          at: c().b === 'opened' ? 0 : (c().b as number) + 1,
                        },
                      })
                    }
                  />
                </div>
              </>
            );
          }}
        </Show>

        {/* RAW frame strip over the picture */}
        <Show when={showRawStrip() && !s().frame}>
          <RawStrip s={s()} update={update} />
        </Show>

        {/* Left 52px quick-scroll rail + 308px scroller */}
        <div
          class="absolute left-0"
          style={{
            top: `${layout().tools.y}px`,
            height: `${layout().tools.h}px`,
            width: `${RAIL + layout().column}px`,
            ...(hideColumn() ? { opacity: 0, 'pointer-events': 'none' } : {}),
            transition: 'opacity 180ms ease-out',
          }}
        >
          {/* 60px Quick-Scroll Rail */}
          <div
            class="absolute inset-y-0 left-0 flex flex-col items-center gap-[3px] overflow-y-auto pt-[6px] pb-[8px]"
            style={{ ...RAIL_SURFACE, width: `${RAIL}px`, 'scrollbar-width': 'none' }}
          >
            <For each={topSections()}>
              {(sec) => {
                const isChosen = () => railActive() === sec;
                const isLit = () => isRailFocused(sec);
                const dimmed = () => s().filmOnly && SETTING_GROUPS.includes(sec as SettingGroupId);
                const filmExpanded = () => sec === 'film' && !s().collapsed.film;
                const topBtn = (compact = false) => (
                  <button
                    type="button"
                    aria-label={sec}
                    class={`relative flex shrink-0 items-center justify-center transition-opacity duration-150 ${compact ? 'size-[38px]' : 'size-[42px]'}`}
                    style={{
                      'border-radius': 'var(--m-radius-rail, 11px)',
                      ...(isLit()
                        ? { ...SELECTED, 'box-shadow': FOCUS_RING }
                        : isChosen()
                          ? SELECTED
                          : {}),
                      opacity: dimmed() ? 0.42 : 1,
                    }}
                    onClick={() => {
                      scrollToSection(sec, true);
                      update(enterSection(s(), sec));
                    }}
                  >
                    <RailIcon
                      id={sec}
                      color={isChosen() || isLit() ? '#fff' : 'rgb(255 255 255 / 0.6)'}
                      size={compact ? 21 : 23}
                    />
                    <Show when={sec === 'film' && dirtyFilm()}>
                      <span
                        class="absolute top-[3px] right-[3px] size-[6px] rounded-full"
                        style={{ background: AMBER, 'box-shadow': '0 0 0 1.5px #000' }}
                      />
                    </Show>
                  </button>
                );
                return (
                  <Show when={filmExpanded()} fallback={topBtn(false)}>
                    <div
                      class="my-[2px] flex flex-col items-center gap-[2px] p-[3px]"
                      style={{
                        ...RAIL_CAPSULE_STYLE,
                        'border-radius': 'var(--m-radius-rail, 11px)',
                      }}
                    >
                      {topBtn(true)}
                      <For each={FILM_TOOLS}>
                        {(tool) => {
                          const toolChosen = () => railActive() === tool;
                          const toolLit = () => isRailFocused(tool);
                          return (
                            <button
                              type="button"
                              aria-label={FILM_TOOL_NAMES[tool]}
                              class="relative flex size-[36px] shrink-0 items-center justify-center"
                              style={{
                                'border-radius': 'var(--m-radius-btn, 9px)',
                                ...(toolLit()
                                  ? { ...SELECTED, 'box-shadow': FOCUS_RING }
                                  : toolChosen()
                                    ? SELECTED
                                    : {}),
                              }}
                              onClick={() => {
                                scrollToSection(tool, true);
                                update(enterSection(s(), tool));
                              }}
                            >
                              <RailIcon id={tool} color="rgba(255,255,255,0.9)" size={20} />
                              <Show when={isFilmToolEdited(s(), tool)}>
                                <span
                                  class="absolute top-[2px] right-[2px] size-[6px] rounded-full"
                                  style={{ background: AMBER, 'box-shadow': '0 0 0 1.5px #000' }}
                                />
                              </Show>
                            </button>
                          );
                        }}
                      </For>
                    </div>
                  </Show>
                );
              }}
            </For>
          </div>

          {/* 2x2 or 3x3 Numbers sheet over scroller */}
          <Show when={s().numbers}>
            <NumbersSheet s={s()} update={update} />
          </Show>

          {/* 308px Scroller (50% total column with 52px rail) */}
          <Scroller
            ref={(element) => (scroller = element)}
            class="absolute inset-y-0 px-[6px]"
            style={{
              left: `${RAIL}px`,
              width: `${layout().column}px`,
              visibility: s().numbers ? 'hidden' : undefined,
            }}
          >
            {/* 1. [if mode === 'raw'] RAW CONVERSION (flush Focal Group in Fujimod, spaced single-stroke tiles in High Contrast / Glass) */}
            <Show when={s().mode === 'raw'}>
              <section
                ref={(el) => (sectionRefs.raw = el)}
                class="pt-[5px] pb-[6px]"
                style={sectionEnd('raw')}
              >
                <SectionHeading
                  icon="raw"
                  title={
                    s().frame
                      ? 'THIS FRAME AND VARIANTS'
                      : s().versioned
                        ? 'RAW VARIANTS'
                        : 'RAW CONVERSION'
                  }
                  collapsed={s().collapsed.raw}
                  focused={isHeadingFocused('raw')}
                  onToggle={() => toggleSection('raw')}
                  accessory={
                    <Show when={s().collapsed.raw}>
                      <span
                        class="shrink-0 text-[13px] leading-none font-medium tracking-[0.03em] whitespace-nowrap tabular-nums"
                        style={{ color: 'rgb(255 255 255 / 0.65)' }}
                      >
                        {rawList().length > 1
                          ? `${activeVersionObj() && (s().activeVersion ?? 0) > 0 ? `${activeVersionObj()!.label} · ` : ''}${s().crop}/${rawList().length}`
                          : `${activeRawFrame(s()).name.replace(/\.RAF$/i, '')}${activeVersionObj() && (s().activeVersion ?? 0) > 0 ? ` · ${activeVersionObj()!.label}` : ''}`}
                      </span>
                    </Show>
                  }
                />
                <Reveal open={!s().collapsed.raw}>
                  <div
                    class="flex flex-col"
                    style={{ ...GROUP_CARD_STYLE, gap: 'var(--m-group-gap)' }}
                  >
                    <Show when={!s().frame && s().versioned && s().versions?.length}>
                      {versionRow()}
                    </Show>
                    <Show when={!s().frame && (!s().versioned || rawList().length > 1)}>
                      <div
                        class="flex h-[46px] items-center gap-[8px] px-[10px]"
                        data-focused={isRawFocused('strip') ? '' : undefined}
                        style={CELL(isRawFocused('strip'))}
                        onPointerDown={() =>
                          update({ ...s(), focus: { kind: 'raw', item: 'strip' } })
                        }
                      >
                        <div class="flex min-w-0 grow flex-col gap-[2px]">
                          <span class="truncate text-[18px] leading-none font-semibold text-white">
                            {activeRawFrame(s()).name}
                          </span>
                          <span class="truncate text-[13px] leading-none text-white/60 tabular-nums">
                            {activeRawFrame(s()).info}
                          </span>
                        </div>
                        <span class="shrink-0 text-[16px] leading-none text-white/70 tabular-nums">
                          {s().crop}/{rawList().length}
                        </span>
                      </div>
                    </Show>
                    <Show when={s().frame}>
                      {(frame) => (
                        <div
                          class="flex h-[46px] items-center gap-[8px] px-[10px]"
                          data-anchor="raw-frame"
                          data-focused={isRawFocused('strip') ? '' : undefined}
                          style={CELL(isRawFocused('strip'))}
                          onPointerDown={() =>
                            update({ ...s(), focus: { kind: 'raw', item: 'strip' } })
                          }
                          onClick={() =>
                            update(
                              openFrameActions({ ...s(), focus: { kind: 'raw', item: 'strip' } }),
                            )
                          }
                        >
                          <div class="flex min-w-0 grow flex-col gap-[2px]">
                            <span class="truncate text-[18px] leading-none font-semibold text-white">
                              {`${frame().name} · ${versionName(s(), s().activeVersion ?? 0)}`}
                            </span>
                            <span class="truncate text-[13px] leading-none text-white/60 tabular-nums">
                              {frame().info}
                            </span>
                          </div>
                          <Chevron dir="right" size={12} color="rgb(255 255 255 / 0.5)" />
                        </div>
                      )}
                    </Show>
                    {/* The conversion's settings and actions, as a grid of menu rows: the arrows
                      move among them and OK opens a row's list. */}
                    <div class="grid grid-cols-2" style={{ gap: 'var(--m-group-gap)' }}>
                      <For each={s().frame ? FRAME_GRID.slice(1).flat() : [0, 1, 2, 3, 4, 5]}>
                        {(item) => rawCell(item)}
                      </For>
                      <Show when={!s().frame}>
                        <MenuTile
                          value="REFLECT COND."
                          focused={isRawFocused('reflect')}
                          run={() =>
                            update(
                              requestReflectShootingCond({
                                ...s(),
                                focus: { kind: 'raw', item: 'reflect' },
                              }),
                            )
                          }
                        />
                        <Show
                          when={s().versioned}
                          fallback={
                            <MenuTile
                              value={s().created === s().crop ? 'CREATED' : 'CREATE JPEG'}
                              focused={isRawFocused('create')}
                              accent={s().created === s().crop && !isRawFocused('create')}
                              run={() => {
                                update({
                                  ...s(),
                                  created: s().crop,
                                  focus: { kind: 'raw', item: 'create' },
                                });
                                props.onCreateJpeg?.(activeRawFrame(s()));
                              }}
                            />
                          }
                        >
                          <MenuTile
                            value="NEW VARIANT"
                            focused={isRawFocused('newVersion')}
                            run={() => props.onNewVersion?.()}
                          />
                        </Show>
                        <Show when={rawList().length > 1 && showPickedBatch()}>
                          <MenuTile
                            value={`${s().versioned ? 'APPLY ' : ''}PICKED (${pickedRaws().length})`}
                            focused={isRawFocused('createPicked')}
                            run={() => {
                              const frames = pickedRaws();
                              update({
                                ...s(),
                                created: s().crop,
                                createdAll: true,
                                focus: { kind: 'raw', item: 'createPicked' },
                              });
                              props.onCreateBatch?.(frames, 'PICKED');
                            }}
                          />
                        </Show>
                        <Show when={rawList().length > 1}>
                          <MenuTile
                            wide={!showPickedBatch()}
                            value={
                              s().createdAll
                                ? s().versioned
                                  ? `APPLIED ALL ${rawList().length}`
                                  : `CREATED ALL ${rawList().length}`
                                : s().versioned
                                  ? `APPLY ALL (${rawList().length})`
                                  : `CREATE ALL (${rawList().length})`
                            }
                            focused={isRawFocused('createAll')}
                            accent={Boolean(s().createdAll) && !isRawFocused('createAll')}
                            run={() => {
                              const frames = rawList();
                              update({
                                ...s(),
                                created: s().crop,
                                createdAll: true,
                                focus: { kind: 'raw', item: 'createAll' },
                              });
                              props.onCreateBatch?.(frames, 'ALL');
                            }}
                          />
                        </Show>
                      </Show>
                    </div>
                  </div>
                </Reveal>
              </section>
            </Show>

            {/* 1b. [a shot opened from playback] CROP */}
            <Show when={s().mode === 'raw' && s().shotCrop}>
              <section
                ref={(el) => (sectionRefs.crop = el)}
                class="pt-[4px] pb-[4px]"
                style={sectionEnd('crop')}
              >
                <SectionHeading
                  icon="crop"
                  title="CROP"
                  collapsed={s().collapsed.crop}
                  divided={divided('crop')}
                  focused={isHeadingFocused('crop')}
                  onToggle={() => toggleSection('crop')}
                />
                <Reveal open={!s().collapsed.crop}>
                  <div
                    class="grid grid-cols-6"
                    style={{ ...GROUP_CARD_STYLE, gap: 'var(--m-group-gap)' }}
                  >
                    {/* Six columns: a row's cells share them evenly. */}
                    <For each={CROP_GRID.flat()}>
                      {(item) =>
                        item === 'position' || item === 'size' || item === 'uncrop' ? (
                          <div
                            class="grid"
                            style={{ 'grid-column': item === 'uncrop' ? 'span 6' : 'span 3' }}
                          >
                            {rawCell(item)}
                          </div>
                        ) : (
                          rawCell(item)
                        )
                      }
                    </For>
                  </div>
                </Reveal>
              </section>
            </Show>

            {/* 2. CUSTOM SETTINGS: one heading until opened; then the file's menu rows */}
            <section
              ref={(el) => (sectionRefs.recipe = el)}
              class="pt-[4px] pb-[4px]"
              style={sectionEnd('recipe')}
            >
              <SectionHeading
                icon="recipe"
                title={
                  props.layers?.context === 'recipe'
                    ? 'CUSTOM SETTING'
                    : props.layers?.context === 'raw'
                      ? 'PRESETS'
                      : 'CUSTOM SETTINGS'
                }
                collapsed={s().collapsed.recipe}
                divided={divided('recipe')}
                focused={isHeadingFocused('recipe')}
                onToggle={() => toggleSection('recipe')}
                accessory={
                  <Show when={s().collapsed.recipe}>
                    <span class="flex items-center gap-[6px]">
                      <Show
                        when={props.layers}
                        fallback={
                          <>
                            <SlotBadge slot={s().slot} />
                            <Show when={dirtyRecipe()}>
                              <EditedDot />
                            </Show>
                          </>
                        }
                      >
                        {(stack) => (
                          <For
                            each={stack()
                              .active.filter(
                                (m) =>
                                  m.code !== 'OFF' && (!stack().solo || m.code === stack().solo),
                              )
                              .slice(-4)}
                            keyed={(m) => m.id}
                          >
                            {(m) => (
                              <span class="text-[13px] font-semibold" style={{ color: m().color }}>
                                {m().code}
                                {m().dirty ? '•' : ''}
                              </span>
                            )}
                          </For>
                        )}
                      </Show>
                    </span>
                  </Show>
                }
              />
              <Reveal open={!s().collapsed.recipe}>
                <Show when={custom()}>
                  {(custom) => (
                    <MenuGrid>
                      <For each={CUSTOM_SLOTS}>
                        {(slot) => (
                          <MenuTile
                            wide
                            value={
                              <>
                                <SlotBadge slot={slot} />
                                {customOf(slot)?.name ?? ''}
                              </>
                            }
                            idle={!customOf(slot)}
                            focused={isRecipeFocused(slot)}
                            anchor={`custom-${slot}`}
                            run={() => {
                              update({ ...s(), focus: { kind: 'recipe', item: slot } });
                              if (customOf(slot)) custom().apply(slot);
                            }}
                          />
                        )}
                      </For>
                      <MenuTile
                        wide
                        value="SAVE TO C…"
                        focused={isRecipeFocused('saveto')}
                        anchor="custom-saveto"
                        opens
                        run={() => {
                          update({ ...s(), focus: { kind: 'recipe', item: 'saveto' } });
                          custom().saveTo();
                        }}
                      />
                      <MenuTile
                        wide
                        value="COPY FROM FRAME…"
                        focused={isRecipeFocused('copyframe')}
                        anchor="custom-copyframe"
                        opens
                        run={() => {
                          update({ ...s(), focus: { kind: 'recipe', item: 'copyframe' } });
                          custom().copyFrame();
                        }}
                      />
                      <Show
                        when={s().frame?.copied ?? s().copySources?.[s().copiedFrom ?? -1]?.name}
                      >
                        {(copied) => (
                          <MenuTile
                            wide
                            value={`COPY FROM ${copied()}`}
                            focused={isRecipeFocused('copylast')}
                            anchor="custom-copylast"
                            run={() => {
                              update({ ...s(), focus: { kind: 'recipe', item: 'copylast' } });
                              custom().copyLast();
                            }}
                          />
                        )}
                      </Show>
                    </MenuGrid>
                  )}
                </Show>
                <Show when={!custom()}>
                  <Show when={s().layerRows}>
                    {(rows) => (
                      <MenuGrid>
                        <For each={rows()} keyed={(r) => r.item}>
                          {(entry) => {
                            const item = () => entry().item;
                            const mark = () =>
                              typeof item() === 'number'
                                ? props.layers?.active[Number(item())]
                                : undefined;
                            const focused = () => isRecipeFocused(item());
                            return (
                              <div
                                data-focused={focused() ? '' : undefined}
                                data-anchor={'layer-' + item()}
                                class="layer-line col-span-2"
                                style={CELL(focused())}
                              >
                                <Show
                                  when={mark()}
                                  fallback={
                                    <button class="layer-action" onClick={() => runRecipe(item())}>
                                      <span>{entry().label}</span>
                                      {item() === 'auto' ? (
                                        AUTO_UPDATE[s().recipeAutoUpdate ? 1 : 0]
                                      ) : (
                                        <Chevron dir="right" size={12} />
                                      )}
                                    </button>
                                  }
                                >
                                  {(m) => (
                                    <>
                                      <span class="layer-edge" style={{ background: m().color }} />
                                      <button
                                        aria-label="Previous slot"
                                        class="layer-arrow"
                                        onClick={() => props.layers?.step(Number(item()), -1)}
                                      >
                                        <Chevron dir="left" size={14} />
                                      </button>
                                      <button class="layer-name" onClick={() => runRecipe(item())}>
                                        <span style={{ color: m().color }}>{m().name}</span>
                                        <strong>
                                          {m().code} {m().recipe}
                                          {m().dirty ? ' •' : ''}
                                        </strong>
                                      </button>
                                      <button
                                        aria-label="Next slot"
                                        class="layer-arrow"
                                        onClick={() => props.layers?.step(Number(item()), 1)}
                                      >
                                        <Chevron dir="right" size={14} />
                                      </button>
                                    </>
                                  )}
                                </Show>
                              </div>
                            );
                          }}
                        </For>
                      </MenuGrid>
                    )}
                  </Show>
                  <Show when={!s().layerRows}>
                    <MenuGrid>
                      <MenuTile
                        wide
                        label="NAME"
                        typed
                        value={
                          <>
                            <SlotBadge slot={s().slot} />
                            {s().recipeName}
                          </>
                        }
                        edited={dirtyRecipe()}
                        idle={s().recipeProtected}
                        focused={isRecipeFocused('name')}
                        opens={!s().recipeProtected}
                        run={() => runRecipe('name')}
                      />
                      <MenuTile
                        label="AUTHOR"
                        typed
                        value={s().recipeAuthor || '—'}
                        focused={isRecipeFocused('author')}
                        opens
                        run={() => runRecipe('author')}
                      />
                      <MenuTile
                        label="AUTO UPDATE"
                        value={AUTO_UPDATE[s().recipeAutoUpdate ? 1 : 0]}
                        focused={isRecipeFocused('auto')}
                        anchor="recipe-auto"
                        opens
                        run={() => runRecipe('auto')}
                      />
                      <MenuTile
                        label="MOVE TO"
                        value={s().slot || 'LIBRARY'}
                        focused={isRecipeFocused('move')}
                        anchor="recipe-move"
                        opens
                        run={() => runRecipe('move')}
                      />
                      <MenuTile
                        label="PROTECT"
                        value={PROTECT[s().recipeProtected ? 1 : 0]}
                        focused={isRecipeFocused('protect')}
                        anchor="recipe-protect"
                        opens
                        run={() => runRecipe('protect')}
                      />
                      <MenuTile
                        wide
                        value="SETTING CONTROL"
                        focused={isRecipeFocused('control')}
                        opens
                        run={() => runRecipe('control')}
                      />
                      <MenuTile
                        value="SAVE"
                        idle={!dirtyRecipe() || s().recipeProtected}
                        focused={isRecipeFocused('save')}
                        run={() => runRecipe('save')}
                      />
                      <MenuTile
                        value="SAVE AS NEW"
                        focused={isRecipeFocused('saveas')}
                        run={() => runRecipe('saveas')}
                      />
                      <MenuTile
                        value="RESET"
                        idle={!dirtyRecipe()}
                        focused={isRecipeFocused('reset')}
                        run={() => runRecipe('reset')}
                      />
                      <MenuTile
                        value="OPEN"
                        focused={isRecipeFocused('open')}
                        anchor="open-recipe"
                        opens
                        run={() => runRecipe('open')}
                      />
                      <MenuTile
                        wide
                        value="SHOW QR CODE"
                        focused={isRecipeFocused('share')}
                        run={() => runRecipe('share')}
                      />
                    </MenuGrid>
                  </Show>
                </Show>
              </Reveal>
            </section>

            {/* 3. FILM SIMULATION: its strip always; opened, tools first then file actions */}
            <section
              ref={(el) => (sectionRefs.film = el)}
              class="pt-[4px] pb-[4px]"
              style={sectionEnd('film')}
            >
              <SectionHeading
                icon="film"
                title="FILM SIMULATION"
                collapsed={s().collapsed.film}
                divided={divided('film')}
                focused={isHeadingFocused('film')}
                onToggle={() => toggleSection('film')}
                accessory={
                  <span class="flex items-center gap-[6px]">
                    <For each={props.layers?.rows.film} keyed={(m) => m.id}>
                      {(m) => (
                        <span class="text-[13px] font-semibold" style={{ color: m().color }}>
                          {m().code}
                        </span>
                      )}
                    </For>
                    <Show when={s().collapsed.film && dirtyFilm()}>
                      <EditedDot />
                    </Show>
                    <Show when={!s().frame}>
                      <span
                        class="text-[12px] leading-none font-semibold tracking-[0.06em]"
                        style={{ color: 'rgb(255 255 255 / 0.56)' }}
                      >
                        TOOLS
                      </span>
                    </Show>
                  </span>
                }
              />

              <div style={GROUP_CARD_STYLE}>
                <div
                  {...filmHold}
                  data-owner={props.layers?.rows.film.at(-1)?.code}
                  data-focused={s().focus.kind === 'film-tiles' ? '' : undefined}
                  class="relative flex items-center"
                  style={{
                    height: `${ROW_H}px`,
                    'padding-right': `${ROW_INSET.right}px`,
                    ...(flush() ? CELL(s().focus.kind === 'film-tiles') : {}),
                  }}
                >
                  <div
                    class="flex shrink-0 items-center justify-center self-stretch"
                    style={{ width: `${ICON_COL}px` }}
                    onClick={() => update({ ...s(), focus: { kind: 'film-tiles' } })}
                  >
                    <Show when={flush() && s().filmId !== s().savedFilmId}>
                      <span class="absolute top-[7px] left-[36px]">
                        <EditedDot />
                      </span>
                    </Show>
                    <RowIconView
                      icon={{ stock: 0x5f3 }}
                      color={s().focus.kind === 'film-tiles' ? '#fff' : 'rgb(255 255 255 / 0.72)'}
                    />
                  </div>
                  <Choice
                    items={filmItems()}
                    value={Math.max(
                      0,
                      s().films.findIndex((e) => e.id === s().filmId),
                    )}
                    width={controlWidth()}
                    height={ROW_H - ROW_INSET.top - ROW_INSET.bottom}
                    focused={s().focus.kind === 'film-tiles'}
                    changed={!flush() && s().filmId !== s().savedFilmId}
                    bare={flush()}
                    pick={(idx) => {
                      const target = s().films[idx];
                      if (target)
                        update(
                          requestFilmSelect({ ...s(), focus: { kind: 'film-tiles' } }, target.id),
                        );
                    }}
                    onFocus={() => update({ ...s(), focus: { kind: 'film-tiles' } })}
                  />
                </div>
              </div>

              <Reveal open={!s().collapsed.film}>
                {/* Film tools first (Tone Curve, Chroma, Color Mix, Luma Sat) so pressing OK
                  on a Film Sim lands immediately on the curve without 200px of disabled metadata. */}
                <div
                  class="-mx-[6px] mt-[4px] px-[6px] pt-[8px] pb-[8px]"
                  style={RECESSED_WELL_STYLE}
                >
                  {/* 3a. TONE CURVE */}
                  <div ref={(el) => (sectionRefs.curve = el)} class="pb-[10px]">
                    <ToolHeading
                      tool="curve"
                      s={s()}
                      update={update}
                      focused={isToolHeaderFocused('curve')}
                    />

                    <div
                      data-focused={isCurveFocused() ? '' : undefined}
                      class="relative p-[4px]"
                      style={{
                        background: 'rgba(0,0,0,0.28)',
                        'border-radius': 'var(--m-radius-card, 11px)',
                        ...FULL_BLEED,
                        ...toolFrame(isCurveFocused()),
                      }}
                      onClick={() => update({ ...s(), focus: { kind: 'film-curve' } })}
                    >
                      {/* Expand button + ALL | R | G | B channel tabs right inside the curve card */}
                      <div class="flex items-center justify-between px-[4px] pt-[2px] pb-[2px]">
                        <button
                          type="button"
                          class="flex size-[26px] items-center justify-center"
                          style={{
                            background: 'rgb(255 255 255 / 0.12)',
                            'border-radius': 'var(--m-radius-btn, 6px)',
                          }}
                          onPointerDown={(e) => e.stopPropagation()}
                          onClick={() =>
                            update({
                              ...s(),
                              focus: { kind: 'film-curve' },
                              inside: true,
                              fullCurve: true,
                            })
                          }
                        >
                          <ExpandIcon />
                        </button>
                        <CurveChannelTabs
                          channel={s().curveChannel}
                          film={shown().film}
                          onSelect={(curveChannel) =>
                            update({ ...s(), curveChannel, focus: { kind: 'film-curve' } })
                          }
                        />
                      </div>

                      <CurveGraph
                        film={shown().film}
                        opened={activeFilm().film}
                        channel={s().curveChannel}
                        histogram={histogram()}
                        width={rowWidth() - 8}
                        height={148}
                        focus={s().inside && isCurveFocused() ? s().knot : -1}
                        bend={s().inside && isCurveFocused() && s().bend}
                        set={(film) => update({ ...s(), film })}
                        focusKnot={(knot) =>
                          update({ ...s(), knot, focus: { kind: 'film-curve' }, inside: true })
                        }
                        active={s().inside && isCurveFocused()}
                      />
                      <div class="h-[20px] px-[6px] pt-[2px] text-[13px] leading-none font-medium text-white/80 tabular-nums">
                        {s().inside && isCurveFocused()
                          ? knotReadout(shown().film, s().curveChannel, s().knot, s().bend)
                          : ''}
                      </div>
                    </div>
                  </div>

                  {/* 3b. CHROMA */}
                  <div
                    ref={(el) => (sectionRefs.chroma = el)}
                    class="-mx-[6px] px-[6px] pt-[10px] pb-[8px]"
                    style={{ 'box-shadow': 'var(--m-subdivider, var(--m-divider))' }}
                  >
                    <ToolHeading
                      tool="chroma"
                      s={s()}
                      update={update}
                      focused={isToolHeaderFocused('chroma')}
                    />

                    <ColorWheel film={shown().film} set={(film) => update({ ...s(), film })} />
                    <For each={CHROMA_SCALES}>
                      {(c, k) => (
                        <div
                          class="py-[2px]"
                          style={FULL_BLEED}
                          data-focused={isChromaFocused(k() as 0 | 1 | 2) ? '' : undefined}
                        >
                          <Dial
                            name={c.name}
                            value={c.get(shown().film)}
                            min={c.min}
                            max={c.max}
                            step={c.step}
                            width={rowWidth()}
                            focused={isChromaFocused(k() as 0 | 1 | 2)}
                            changed={c.get(s().film) !== c.get(activeFilm().film)}
                            track={c.track}
                            onFocus={() =>
                              update({
                                ...s(),
                                focus: { kind: 'film-chroma', row: k() as 0 | 1 | 2 },
                                inside: false,
                              })
                            }
                            set={(v) =>
                              update({
                                ...s(),
                                focus: { kind: 'film-chroma', row: k() as 0 | 1 | 2 },
                                film: c.put(s().film, v),
                              })
                            }
                          />
                        </div>
                      )}
                    </For>
                    <ToolRow
                      name="NUMBERS"
                      value="2×2"
                      focused={isChromaFocused(3)}
                      open={() =>
                        update({
                          ...s(),
                          focus: { kind: 'film-chroma', row: 3 },
                          numbers: { tool: 'chroma', cell: 0 },
                        })
                      }
                    />
                  </div>

                  {/* 3c. COLOR MIX */}
                  <div
                    ref={(el) => (sectionRefs.mix = el)}
                    class="-mx-[6px] px-[6px] pt-[10px] pb-[8px]"
                    style={{ 'box-shadow': 'var(--m-subdivider, var(--m-divider))' }}
                  >
                    <ToolHeading
                      tool="mix"
                      s={s()}
                      update={update}
                      focused={isToolHeaderFocused('mix')}
                    />

                    <Scope
                      film={shown().film}
                      shot={shotOf(s())}
                      chosen={s().primary}
                      choose={(primary) =>
                        update({ ...s(), primary, focus: { kind: 'film-mix', row: 0 } })
                      }
                      set={(film) => update({ ...s(), film })}
                    />
                    <div
                      data-focused={isMixFocused('chips') ? '' : undefined}
                      class="my-[2px] flex gap-[4px] rounded-[10px] p-[4px]"
                      style={{ ...FULL_BLEED, ...TRACK(isMixFocused('chips')) }}
                      onPointerDown={() =>
                        update({ ...s(), focus: { kind: 'film-mix', row: 'chips' } })
                      }
                    >
                      <For each={MIX}>
                        {(mix, p) => (
                          <button
                            type="button"
                            class="flex h-[34px] flex-1 items-center justify-center gap-[5px] rounded-[8px] text-[16px] leading-none font-medium"
                            style={
                              s().primary === p() ? CHOSEN : { color: 'rgb(255 255 255 / 0.75)' }
                            }
                            onClick={() =>
                              update({
                                ...s(),
                                primary: p(),
                                focus: { kind: 'film-mix', row: 'chips' },
                              })
                            }
                          >
                            <Swatch film={shown().film} mix={p()} />
                            {mix.name}
                          </button>
                        )}
                      </For>
                    </div>
                    <For each={[0, 1] as const}>
                      {(k) => {
                        const c = () => mixScales(s().primary)[k];
                        return (
                          <div
                            class="py-[2px]"
                            style={FULL_BLEED}
                            data-focused={isMixFocused(k) ? '' : undefined}
                          >
                            <Dial
                              name={c().name}
                              value={c().get(shown().film)}
                              min={c().min}
                              max={c().max}
                              step={c().step}
                              width={rowWidth()}
                              focused={isMixFocused(k)}
                              changed={c().get(s().film) !== c().get(activeFilm().film)}
                              track={c().track}
                              onFocus={() =>
                                update({
                                  ...s(),
                                  focus: { kind: 'film-mix', row: k },
                                  inside: false,
                                })
                              }
                              set={(v) =>
                                update({
                                  ...s(),
                                  focus: { kind: 'film-mix', row: k },
                                  film: c().put(s().film, v),
                                })
                              }
                            />
                          </div>
                        );
                      }}
                    </For>
                    <ToolRow
                      name="NUMBERS"
                      value="3×3"
                      focused={isMixFocused('numbers')}
                      open={() =>
                        update({
                          ...s(),
                          focus: { kind: 'film-mix', row: 'numbers' },
                          numbers: { tool: 'mix', cell: 1 },
                        })
                      }
                    />
                  </div>

                  {/* 3d. LUMA SAT */}
                  <div
                    ref={(el) => (sectionRefs.luma = el)}
                    class="-mx-[6px] px-[6px] pt-[10px] pb-[8px]"
                    style={{ 'box-shadow': 'var(--m-subdivider, var(--m-divider))' }}
                  >
                    <ToolHeading
                      tool="luma"
                      s={s()}
                      update={update}
                      focused={isToolHeaderFocused('luma')}
                    />

                    <div
                      data-focused={isLumaFocused() ? '' : undefined}
                      class="p-[6px]"
                      style={{
                        background: 'rgba(0,0,0,0.28)',
                        'border-radius': 'var(--m-radius-card, 11px)',
                        ...FULL_BLEED,
                        ...toolFrame(isLumaFocused()),
                      }}
                      onClick={() => update({ ...s(), focus: { kind: 'film-luma' } })}
                    >
                      <ToneGraph
                        film={shown().film}
                        opened={activeFilm().film}
                        width={rowWidth() - 12}
                        height={132}
                        band={s().band}
                        inside={s().inside && isLumaFocused()}
                        set={(film) => update({ ...s(), film })}
                        focusBand={(band) =>
                          update({ ...s(), band, focus: { kind: 'film-luma' }, inside: true })
                        }
                      />
                      <div class="h-[20px] px-[4px] pt-[4px] text-[13px] leading-none font-medium text-white/80 tabular-nums">
                        {s().inside && isLumaFocused()
                          ? `${BAND_NAMES[s().band]} · ${signed(s().film.bands[s().band])}%`
                          : ''}
                      </div>
                    </div>
                  </div>
                </div>
                {/* Film file actions below the tools: custom card films show full metadata,
                    stock films show only actionable rows (no grayed-out NAME/AUTHOR/SAVE). */}
                <div class="mt-[4px]">
                  <Show
                    when={activeFilm().isCard}
                    fallback={
                      <MenuGrid>
                        <MenuTile
                          value="SAVE AS NEW"
                          focused={isFilmActionFocused('saveas')}
                          run={() => update(openSaveFilmKeyboard(s()))}
                        />
                        <MenuTile
                          value="SHOW QR CODE"
                          focused={isFilmActionFocused('share')}
                          run={() =>
                            update({
                              ...s(),
                              focus: { kind: 'film-action', action: 'share' },
                              qr: 'film',
                            })
                          }
                        />
                        <MenuTile
                          label="AUTO UPDATE"
                          value={AUTO_UPDATE[s().filmAutoUpdate ? 1 : 0]}
                          focused={isFilmActionFocused('auto')}
                          anchor="film-auto"
                          opens
                          run={() =>
                            update(
                              press(
                                { ...s(), focus: { kind: 'film-action', action: 'auto' } },
                                'ok',
                              ),
                            )
                          }
                        />
                        <MenuTile
                          value="RESET"
                          idle={!dirtyFilm()}
                          focused={isFilmActionFocused('reset')}
                          run={() => update(resetFilmEdits(s()))}
                        />
                      </MenuGrid>
                    }
                  >
                    <MenuGrid>
                      <MenuTile
                        wide
                        label="NAME"
                        typed
                        value={activeFilm().name}
                        edited={dirtyFilm()}
                        opens
                        focused={isFilmActionFocused('name')}
                        run={() =>
                          update(
                            press({ ...s(), focus: { kind: 'film-action', action: 'name' } }, 'ok'),
                          )
                        }
                      />
                      <MenuTile
                        label="AUTHOR"
                        typed
                        value={activeFilm().author || '—'}
                        opens
                        focused={isFilmActionFocused('author')}
                        run={() =>
                          update(
                            press(
                              { ...s(), focus: { kind: 'film-action', action: 'author' } },
                              'ok',
                            ),
                          )
                        }
                      />
                      <MenuTile
                        label="AUTO UPDATE"
                        value={AUTO_UPDATE[s().filmAutoUpdate ? 1 : 0]}
                        focused={isFilmActionFocused('auto')}
                        anchor="film-auto"
                        opens
                        run={() =>
                          update(
                            press({ ...s(), focus: { kind: 'film-action', action: 'auto' } }, 'ok'),
                          )
                        }
                      />
                      <MenuTile
                        value="SAVE"
                        idle={!dirtyFilm()}
                        focused={isFilmActionFocused('update')}
                        run={() => update(updateCardFilm(s()))}
                      />
                      <MenuTile
                        value="SAVE AS NEW"
                        focused={isFilmActionFocused('saveas')}
                        run={() => update(openSaveFilmKeyboard(s()))}
                      />
                      <MenuTile
                        value="RESET"
                        idle={!dirtyFilm()}
                        focused={isFilmActionFocused('reset')}
                        run={() => update(resetFilmEdits(s()))}
                      />
                      <MenuTile
                        value="SHOW QR CODE"
                        focused={isFilmActionFocused('share')}
                        run={() =>
                          update({
                            ...s(),
                            focus: { kind: 'film-action', action: 'share' },
                            qr: 'film',
                          })
                        }
                      />
                    </MenuGrid>
                  </Show>
                </div>
              </Reveal>
            </section>

            {/* 4-7. LIGHT, COLOR, DETAIL, EFFECTS */}
            <For each={SETTING_GROUPS}>
              {(group) => (
                <section
                  ref={(el) => (sectionRefs[group] = el)}
                  class="pt-[4px] pb-[4px] transition-opacity duration-150"
                  style={{ opacity: s().filmOnly ? 0.42 : 1, ...sectionEnd(group) }}
                >
                  <SectionHeading
                    icon={group}
                    title={SETTING_GROUP_TITLES[group]}
                    collapsed={s().collapsed[group]}
                    divided={divided(group)}
                    focused={isHeadingFocused(group)}
                    onToggle={() => toggleSection(group)}
                  />
                  <Reveal open={!s().collapsed[group]}>
                    <div style={GROUP_CARD_STYLE}>
                      <For each={rowsByIcon(group, !!s().frame)}>
                        {(rows) => (
                          <For each={rows}>
                            {(setting, i) => (
                              <SettingRow
                                layers={props.layers}
                                setting={setting}
                                first={i() === 0}
                                flush={flush()}
                                stepped={stepped()}
                                s={s()}
                                update={update}
                              />
                            )}
                          </For>
                        )}
                      </For>
                    </div>
                  </Reveal>
                </section>
              )}
            </For>

            <div class="h-[180px]" />
          </Scroller>
        </div>

        {props.over}

        {/* POSITION and SIZE: the whole screen is the frame and its crop,
            over the column's raised parts too. */}
        <Show when={s().cropAdjust ? s().shotCrop : undefined}>
          {(shotCrop) => (
            <div class="absolute inset-0 z-[25] bg-black">
              <CropStage
                crop={shotCrop()}
                guide={GUIDES[cropGuideOf(s())].id}
                area={{ x: 0, y: 0, w: screen().w, h: screen().h }}
                film={shown().film}
                recipe={shown().recipe}
                filmOnly={s().filmOnly}
                shot={shotOf(s())}
                set={(c) => update({ ...s(), shotCrop: c })}
              />
              <div class="absolute inset-x-0 bottom-0">
                <LegendBar
                  legend={cropAdjustLegend(s())}
                  send={(key) => {
                    if (key === 'ok' || key === 'back') update(press(s(), key));
                  }}
                />
              </div>
            </div>
          )}
        </Show>

        {/* The caption over the picture: the focused row's name, and its value where the row
          shows artwork instead of words */}
        <Show
          when={
            !props.panelHidden &&
            !props.layers?.panel &&
            !s().cropAdjust &&
            !s().compare &&
            !s().wbShift.open &&
            !s().fullCurve &&
            !s().keyboard &&
            !s().pad &&
            !s().switchModal &&
            !s().reflectModal &&
            !s().picker &&
            !s().qr &&
            !s().control &&
            hudTitle()
          }
        >
          <Card
            class="pb-ed-hud absolute flex flex-col items-start gap-[5px] px-[10px] py-[7px]"
            style={{
              left: `${previewView().x + 10}px`,
              top: `${previewView().y + topHudY()}px`,
              'max-width': `${previewView().w - 110}px`,
            }}
          >
            <span class={`font-medium tracking-[0.07em] whitespace-nowrap ${NOTE}`}>
              {hudTitle()}
            </span>
            <Show when={contributors().length && !props.layers?.panel}>
              <div class="flex gap-[7px] text-[16px] font-semibold">
                <For each={contributors()} keyed={(m) => m.id}>
                  {(m, i) => (
                    <button
                      style={{
                        color: m().color,
                        opacity: i() === contributors().length - 1 ? 1 : 0.72,
                      }}
                      onClick={() =>
                        props.layers?.choose(props.layers.active.findIndex((a) => a.id === m().id))
                      }
                    >
                      {m().code}
                      {i() === contributors().length - 1 ? ' ' + m().name : ' ›'}
                      {m().dirty ? ' •' : ''}
                    </button>
                  )}
                </For>
              </div>
            </Show>
            <Show when={hudValue()}>
              {(v) => (
                <span
                  class={`flex items-center gap-[6px] font-normal whitespace-nowrap ${FINE}`}
                  style={{ color: 'rgb(255 255 255 / 0.78)' }}
                >
                  <Show when={hudEdited()}>
                    <EditedDot />
                  </Show>
                  {v()}
                </span>
              )}
            </Show>
          </Card>
        </Show>

        {/* The legend at the picture's corner: what OK does, then Q and PLAY. */}
        <Show
          when={
            !s().wbShift.open &&
            !s().cropAdjust &&
            !s().picker &&
            !s().keyboard &&
            !s().pad &&
            !s().switchModal &&
            !s().reflectModal &&
            !s().qr &&
            !s().control &&
            !props.layers?.panel
          }
        >
          <div
            class="absolute right-[10px] flex flex-col items-end gap-[6px]"
            style={{ bottom: `${screen().h - previewView().y - previewView().h + 10}px` }}
          >
            <Show when={props.layers && !s().compare && focusedLayer() !== undefined}>
              <KeyHint
                glyph="◀ ▶"
                label="CHANGE SLOT"
                tap={() => props.layers?.step(focusedLayer()!, 1)}
              />
            </Show>
            <Show when={props.layers && !s().compare && s().focus.kind !== 'recipe'}>
              <div class="flex gap-[6px]">
                <Show when={props.layers?.context === 'live'}>
                  <KeyHint glyph="Q" label="MENU" tap={() => props.layers?.quick()} />
                </Show>
                <KeyHint
                  glyph="≡"
                  label={
                    props.layers?.context === 'recipe'
                      ? 'RECIPE'
                      : props.layers?.context === 'raw'
                        ? 'PRESETS'
                        : props.layers?.solo
                          ? 'SOLO ' + props.layers.solo
                          : 'STACK'
                  }
                  tap={() => props.layers?.manage()}
                />
              </div>
            </Show>
            <Show when={okLabel()}>
              {(label) => (
                <KeyHint
                  glyph="OK"
                  label={label()}
                  tap={() => (props.layers ? props.layers.confirm() : update(press(s(), 'ok')))}
                />
              )}
            </Show>
            <Show when={!s().fullCurve}>
              <div class="flex gap-[6px]">
                <Show
                  when={
                    props.layers &&
                    focusedSetting() &&
                    focusedSetting()?.id !== 'wb' &&
                    !s().compare
                  }
                >
                  <KeyHint
                    glyph="Fn"
                    label="LAYERS"
                    tap={() => props.layers?.inspect(focusedSetting()!.id)}
                  />
                </Show>
                <Show when={focusedSetting()?.id === 'wb' && !s().compare}>
                  <KeyHint
                    glyph="Fn"
                    label="WB SHIFT"
                    tap={() =>
                      update({
                        ...s(),
                        filmOnly: false,
                        wbShift: { open: true, from: [s().recipe.shiftR, s().recipe.shiftB] },
                      })
                    }
                  />
                </Show>
                <Show when={(isInFilmArea(s().focus) || s().filmOnly) && !s().compare}>
                  <KeyHint
                    glyph="Fn"
                    label="FILM ONLY"
                    accent={s().filmOnly}
                    tap={() => update({ ...s(), filmOnly: !s().filmOnly })}
                  />
                </Show>
                <KeyHint
                  glyph={props.layers ? '⇆' : 'Q'}
                  label="A|B"
                  accent={Boolean(s().compare)}
                  tap={() => update(press(s(), 'q'))}
                />
                <KeyHint
                  glyph="▶"
                  label={
                    props.layers?.context === 'recipe'
                      ? 'LIVE'
                      : props.layers?.context === 'live'
                        ? 'PLAYBACK'
                        : s().frame
                          ? 'PLAYBACK'
                          : s().mode === 'raw'
                            ? 'LIVE'
                            : 'RAW'
                  }
                  accent={s().mode === 'raw'}
                  tap={() =>
                    props.layers
                      ? props.layers.playback()
                      : props.leave
                        ? props.leave()
                        : update(press(s(), 'play'))
                  }
                />
              </div>
            </Show>
          </div>
        </Show>
      </div>

      {/* WB SHIFT 2D flyout */}
      <Show when={s().wbShift.open}>
        <FlyOut
          left={flyOutLeft()}
          rowTop={layout().tools.y + 84}
          height={SHIFT_HEIGHT + SHIFT_CAPTION + 22}
          dismiss={() => update(press(s(), 'back'))}
        >
          <div class="flex flex-col items-center px-[10px] pt-[10px] pb-[2px]">
            <ShiftGrid
              r={s().recipe.shiftR}
              b={s().recipe.shiftB}
              onShift={(shiftR, shiftB) =>
                update({ ...s(), recipe: { ...s().recipe, shiftR, shiftB } })
              }
            />
            <span
              class={`flex h-[30px] items-center font-medium tracking-[0.04em] tabular-nums ${TEXT}`}
            >
              R {signed(s().recipe.shiftR)}&ensp;B {signed(s().recipe.shiftB)}
            </span>
          </div>
        </FlyOut>
      </Show>

      {/* Full-screen Tone Curve */}
      <Show when={s().fullCurve}>
        <div class="absolute inset-0 z-20" style={{ background: 'rgb(0 0 0 / 0.42)' }}>
          <div class="absolute top-[14px] left-[24px]">
            <CurveGraph
              film={shown().film}
              opened={activeFilm().film}
              channel={s().curveChannel}
              histogram={histogram()}
              width={screen().w - 48}
              height={screen().h - 80}
              focus={s().knot}
              bend={s().bend}
              set={(film) => update({ ...s(), film })}
              focusKnot={(knot) => update({ ...s(), knot })}
              active
            />
          </div>
          <div class="absolute top-[18px] left-[28px] flex items-center gap-[10px]">
            <button
              type="button"
              class="flex size-[38px] items-center justify-center rounded-[10px]"
              style={GLASS}
              onClick={() => update({ ...s(), fullCurve: false })}
            >
              <ExpandIcon full />
            </button>
            <CurveChannelTabs
              channel={s().curveChannel}
              film={shown().film}
              onSelect={(curveChannel) => update({ ...s(), curveChannel })}
            />
          </div>
          <div
            class={`absolute bottom-[16px] left-[24px] flex h-[36px] items-center rounded-[12px] px-[12px] font-medium tabular-nums ${SMALL}`}
            style={GLASS}
          >
            {knotReadout(shown().film, s().curveChannel, s().knot, s().bend)}
          </div>
        </div>
      </Show>

      {/* NumberPad */}
      <Show when={s().pad}>
        {(pad) => {
          const target = () => padTarget(s(), pad());
          return (
            <NumberPad
              name={target().name}
              text={pad().text}
              range={`${padText(target().min, target().decimals)} to ${padText(target().max, target().decimals)}`}
              decimals={target().decimals}
              at={pad().at}
              press={(key, at) => update(pressPad(s(), pad(), { press: key, at }))}
            />
          );
        }}
      </Show>

      {/* SETTING CONTROL: the camera's menu as a sheet over the editor */}
      <SettingControlSheet s={s()} update={update} flush={flush()} />

      {/* Pickers (copy-source, open recipe, compare B, RAW option, setting list);
          the frame's actions, SAVE TO and COPY FROM FRAME are sheets. */}
      <Show when={besideRow(s())}>
        {(picker) => {
          const p = () => picker();
          const anchor = () => {
            const q = p();
            if (q.kind === 'copy') return `copy-${q.tool}`;
            if (q.kind === 'open-recipe') return 'open-recipe';
            if (q.kind === 'compare') return 'compare';
            if (q.kind === 'raw-option') return `raw-${q.index}`;
            if (q.kind === 'auto-update') return `${q.of}-auto`;
            if (q.kind === 'protect') return 'recipe-protect';
            if (q.kind === 'move') return 'recipe-move';
            if (q.kind === 'control') return `control-${q.row}`;
            return `setting-${q.settingId}`;
          };
          /* The list's rows are built when the list changes, not as its cursor moves. */
          const list = createMemo(() => {
            const q = p();
            const of =
              q.kind === 'copy'
                ? q.tool
                : q.kind === 'raw-option'
                  ? q.index
                  : q.kind === 'setting-list'
                    ? q.settingId
                    : q.kind === 'auto-update'
                      ? q.of
                      : '';
            return `${q.kind}:${of}`;
          });
          const options = createMemo(() => {
            list();
            const q = untrack(p);
            if (q.kind === 'copy')
              return copySources(
                untrack(() => s().film),
                q.tool,
              ).map((label) => ({ label }));
            if (q.kind === 'open-recipe')
              return stateSavedRecipes(untrack(s)).map((r) => ({ label: `${r.slot} ${r.name}` }));
            if (q.kind === 'compare')
              return [{ label: 'SAVED' }, ...BASES.map((b) => ({ label: b.name }))];
            if (q.kind === 'raw-option')
              return (RAW_OPTIONS[q.index]?.values ?? []).map((v) => ({ label: v }));
            if (q.kind === 'auto-update') return AUTO_UPDATE.map((label) => ({ label }));
            if (q.kind === 'protect') return PROTECT.map((label) => ({ label }));
            if (q.kind === 'move') return PLACES.map((label) => ({ label }));
            if (q.kind === 'control') return SETTING_CONTROL_CHOICES.map((label) => ({ label }));
            const setting = RECIPE_SETTINGS.find((r) => r.id === q.settingId) as
              | ChoiceSetting
              | undefined;
            return (setting?.choices ?? []).map((choice, idx) => {
              const src = choice.icon === undefined ? undefined : stockArtwork(choice.icon);
              return {
                label: choice.name,
                art: src
                  ? (ink: string) => (
                      <Artwork
                        src={src}
                        class="h-[28px] w-[46px]"
                        fillInk={q.settingId === 'wb'}
                        color={ink}
                      />
                    )
                  : undefined,
                more:
                  q.settingId === 'wb'
                    ? () =>
                        update({
                          ...s(),
                          picker: null,
                          filmOnly: false,
                          recipe: { ...s().recipe, wb: idx },
                          wbShift: { open: true, from: [s().recipe.shiftR, s().recipe.shiftB] },
                        })
                    : undefined,
              };
            });
          });
          const currentIdx = () => {
            const q = p();
            if (q.kind === 'copy') return groupSource(s().film, q.tool) ?? 0;
            if (q.kind === 'compare') {
              const b = s().compare?.b;
              return b === 'opened' ? 0 : typeof b === 'number' ? b + 1 : undefined;
            }
            if (q.kind === 'raw-option') return s().raw[q.index];
            if (q.kind === 'setting-list') return s().recipe[q.settingId];
            if (q.kind === 'auto-update')
              return (q.of === 'recipe' ? s().recipeAutoUpdate : s().filmAutoUpdate) ? 1 : 0;
            if (q.kind === 'protect') return s().recipeProtected ? 1 : 0;
            if (q.kind === 'move') return Math.max(0, PLACES.indexOf(s().slot || 'LIBRARY'));
            if (q.kind === 'control') return s().settingControl[q.row];
            return undefined;
          };
          return (
            <AnchoredFlyOut
              anchor={anchor()}
              left={p().kind === 'control' ? screen().w : flyOutLeft()}
              height={flyOutListHeight(options().length)}
              dismiss={() => update(press(s(), 'back'))}
            >
              <div class="flex min-h-0 grow flex-col">
                <PickerList
                  options={options()}
                  at={p().at}
                  current={currentIdx()}
                  choose={(idx) => {
                    const q = p();
                    if (q.kind === 'copy')
                      update({ ...s(), picker: null, film: copyChoice(s().film, q.tool, idx) });
                    else if (q.kind === 'open-recipe') {
                      const chosen = stateSavedRecipes(s())[idx];
                      if (!chosen) return update({ ...s(), picker: null });
                      const entry = s().films.find((f) => f.id === chosen.filmId) ?? s().films[0];
                      update({
                        ...s(),
                        picker: null,
                        slot: chosen.slot,
                        recipeName: chosen.name,
                        recipeAuthor: chosen.author,
                        recipe: { ...chosen.recipe },
                        savedRecipe: { ...chosen.recipe },
                        savedFilmId: entry.id,
                        filmId: entry.id,
                        film: cloneFilm(entry.film),
                      });
                    } else if (q.kind === 'compare') {
                      update({
                        ...s(),
                        picker: null,
                        compare: {
                          b: idx === 0 ? 'opened' : idx - 1,
                          split: s().compare?.split ?? SPLIT,
                        },
                      });
                    } else if (q.kind === 'raw-option') {
                      const raw = [...s().raw];
                      raw[q.index] = idx;
                      update({ ...s(), picker: null, raw });
                    } else if (q.kind === 'protect') {
                      update({ ...s(), picker: null, recipeProtected: idx === 1 });
                    } else if (q.kind === 'control') {
                      update(setControl({ ...s(), picker: null }, q.row, idx));
                    } else if (q.kind === 'move') {
                      update(moveTo({ ...s(), picker: null }, idx));
                    } else if (q.kind === 'auto-update') {
                      update(setAutoUpdate({ ...s(), picker: null }, q.of, idx === 1));
                    } else if (q.kind === 'setting-list') {
                      update({
                        ...s(),
                        picker: null,
                        filmOnly: false,
                        recipe: { ...s().recipe, [q.settingId]: idx },
                      });
                    }
                  }}
                />
              </div>
            </AnchoredFlyOut>
          );
        }}
      </Show>

      {/* SHOW QR CODE: the recipe's or the film's share code over the whole screen */}
      <Show when={s().qr}>
        {(of) => (
          <ShareCode
            name={of() === 'recipe' ? s().recipeName : activeFilm().name}
            close={() => update({ ...s(), qr: null })}
          />
        )}
      </Show>

      {/* Save Film Changes? confirmation on film switch */}
      <Show when={s().switchModal}>
        <FilmSwitchModal s={s()} update={update} />
      </Show>

      {/* Reflect Shooting Conditions? confirmation when edits would be lost */}
      <Show when={s().reflectModal}>
        <ReflectConfirmModal s={s()} update={update} />
      </Show>

      {/* Focal UI Text Keyboard */}
      <Show when={s().keyboard}>{(t) => <Keyboard s={s()} t={t()} update={update} />}</Show>
    </div>
  );
}
