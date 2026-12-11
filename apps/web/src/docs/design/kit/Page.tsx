/* /docs/design/kit/: every term of the kit in every theme, each in the room
   it is drawn in. A screen that needs something these cannot say adds a term
   here rather than drawing its own. */
import { For } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { Artwork, modArtwork, stockArtwork } from '../../../design/artwork';
import { MenuView } from '../../../design/kit/menu';
import { LegendChips } from '../../../design/kit/pieces';
import { PictureView } from '../../../design/kit/picture';
import { PlacesRail } from '../../../design/kit/places';
import { QuestionView } from '../../../design/kit/question';
import type { Legend, Menu, Picture, Places, Question } from '../../../design/kit/terms';
import { ThemedScreen } from '../../../design/kit/theme';
import { Fit } from '../../../design/screen';
import {
  DEFAULT_ACCENTS,
  SWATCHES,
  THEMES,
  THEME_ORDER,
  type ThemeId,
} from '../../../design/themes';
import { SiteFrame } from '../../../ui/SiteFrame';

const nothing = () => {};
const PHOTO = '/features/playback/img/16.webp';

const FRAME_MENU: Menu = {
  title: 'THIS FRAME',
  sections: [
    {
      items: [
        {
          term: 'setting',
          id: 'pick',
          label: 'PICK',
          value: { kind: 'on-off', on: true },
          set: nothing,
        },
        {
          term: 'setting',
          id: 'rating',
          label: 'RATING',
          value: { kind: 'rating', count: 3, max: 5 },
          set: nothing,
        },
        {
          term: 'setting',
          id: 'protect',
          label: 'PROTECT',
          value: { kind: 'on-off', on: false },
          set: nothing,
        },
        {
          term: 'action',
          id: 'raw',
          label: 'RAW CONVERSION',
          detail: 'Kodachrome 64',
          follows: 'opens',
          run: nothing,
        },
        { term: 'action', id: 'crop', label: 'CROP', follows: 'opens', run: nothing },
        {
          term: 'action',
          id: 'load',
          label: 'LOAD RECIPE TO SHOOT',
          detail: 'NO RECIPE',
          disabled: true,
          run: nothing,
        },
      ],
    },
  ],
};

const PLAY_MENU: Menu = {
  title: 'PLAYBACK MENU',
  sections: [
    {
      title: 'SD CARD',
      items: [
        {
          term: 'action',
          id: 'purge',
          label: 'ERASE REJECTS',
          detail: '12 · 444 MB',
          follows: 'destroys',
          run: nothing,
        },
        { term: 'action', id: 'slides', label: 'SLIDE SHOW', follows: 'opens', run: nothing },
      ],
    },
    {
      title: 'GRID',
      items: [
        {
          term: 'setting',
          id: 'cols',
          label: 'GRID SIZE',
          value: { kind: 'steps', steps: ['3 PER ROW', '4 PER ROW', '6 PER ROW'], index: 1 },
          edited: true,
          set: nothing,
        },
        { term: 'fact', label: 'PHOTOS', value: '378' },
      ],
    },
  ],
};

const CHOICES_MENU: Menu = {
  title: 'GRID SIZE',
  sections: [
    {
      items: ['3 PER ROW', '4 PER ROW', '6 PER ROW'].map((label, i) => ({
        term: 'action' as const,
        id: `choice:${i}`,
        label,
        checked: i === 1,
        follows: 'done' as const,
        run: nothing,
      })),
    },
  ],
};

const ERASE: Question = {
  title: 'ERASE',
  message: 'ERASE 100-0378?\nJPEG+RAW · 37 MB',
  answers: [
    { label: 'ERASE THIS FRAME', destroys: true, run: nothing },
    { label: 'ERASE JPEG ONLY', destroys: true, run: nothing },
    { label: 'CANCEL', run: nothing },
  ],
  safe: 2,
};

const QUESTION: Question = {
  title: 'SAVE CUSTOM SETTINGS',
  message: 'C1 holds "Kodachrome 64".\nReplace it with "Classic Negative"?',
  answers: [
    { label: 'CANCEL', run: nothing },
    { label: 'REPLACE', destroys: true, run: nothing },
  ],
  safe: 0,
};

const stock = (id: number) => () => <Artwork src={stockArtwork(id)} color="currentColor" />;
const mod = (slug: string) => () => <Artwork src={modArtwork(slug)} color="currentColor" />;
const LEVELS = [-2, -1, 0, 1, 2].map((n) => (n > 0 ? `+${n}` : n < 0 ? `\u2212${-n}` : '0'));

const LIGHT_MENU: Menu = {
  title: 'LIGHT',
  sections: [
    {
      items: [
        {
          term: 'setting',
          id: 'dr',
          label: 'DYNAMIC RANGE',
          icon: stock(0x5f1),
          value: {
            kind: 'choices',
            choices: [0x575, 0x572, 0x573, 0x574].map((id, i) => ({
              name: ['AUTO', 'DR100', 'DR200', 'DR400'][i],
              art: stock(id),
            })),
            index: 1,
          },
          set: nothing,
        },
        {
          term: 'setting',
          id: 'priority',
          label: 'D RANGE PRIORITY',
          icon: mod('d_range_priority'),
          value: {
            kind: 'choices',
            choices: ['OFF', 'WEAK', 'STRONG', 'AUTO'].map((name) => ({ name })),
            index: 0,
          },
          set: nothing,
        },
        {
          term: 'setting',
          id: 'highlight',
          label: 'HIGHLIGHT TONE',
          icon: stock(0x5f6),
          value: { kind: 'steps', steps: LEVELS, index: 1, zero: 2 },
          edited: true,
          set: nothing,
        },
        {
          term: 'setting',
          id: 'shadow',
          label: 'SHADOW TONE',
          icon: stock(0x607),
          value: { kind: 'steps', steps: LEVELS, index: 3, zero: 2 },
          set: nothing,
        },
        {
          term: 'setting',
          id: 'push',
          label: 'PUSH/PULL',
          value: { kind: 'steps', steps: ['\u22121', '0', '+1', '+2', '+3'], index: 1, zero: 1 },
          set: nothing,
        },
        { term: 'action', id: 'reset', label: 'RESET LIGHT', follows: 'done', run: nothing },
      ],
    },
  ],
};

const EDITOR_PLACES: Places = {
  places: [
    { name: 'FILM', icon: stock(0x5f3) },
    { name: 'LIGHT', icon: stock(0x5f1), edited: true },
    { name: 'COLOR', icon: stock(0x5f0) },
    { name: 'DETAIL', icon: stock(0x605) },
    { name: 'EFFECTS', icon: mod('film_grain') },
  ],
  index: 1,
  set: nothing,
};

const MENU_LEGEND: Legend = [
  { cap: 'left-right', label: 'CHANGE' },
  { cap: 'ok', label: 'OPEN' },
  { cap: 'back', label: 'BACK' },
];

const PICTURE: Picture = {
  title: '100-0378 · V2 OF 3',
  when: '28.11.2026 18:12:00',
  belongs: { text: 'BURST · 4', group: true },
  rating: 3,
  protected: true,
  mark: 'pick',
  file: 'F+RAW',
  exposure: ['1/1000', 'F8', 'ISO 200', '±0'],
  look: { recipe: 'Kodachrome 64', slot: 'C3', size: '3:2 L' },
};

const PICTURE_LEGEND: Legend = [
  { cap: 'q', label: 'ACTIONS' },
  { cap: 'ael', label: 'PICK' },
];

function Photo() {
  return (
    <img src={PHOTO} alt="" class="absolute inset-0 size-full object-cover" draggable={false} />
  );
}

function Column(props: { focus: string }) {
  return (
    <>
      <Photo />
      <div class="k-column">
        <MenuView
          menu={LIGHT_MENU}
          room="column"
          focus={props.focus}
          scroll={0}
          legend={[
            { cap: 'left-right', label: 'CHANGE' },
            { cap: 'q', label: 'EDIT' },
            { cap: 'back', label: 'BACK' },
          ]}
        />
        <PlacesRail places={EDITOR_PLACES} />
      </div>
    </>
  );
}

const TERMS: { name: string; draw: () => JSX.Element }[] = [
  {
    name: 'Column beside a picture: a slider in focus',
    draw: () => <Column focus="highlight" />,
  },
  {
    name: 'Column beside a picture: a strip in focus',
    draw: () => <Column focus="priority" />,
  },
  {
    name: 'Menu, full screen',
    draw: () => <MenuView menu={PLAY_MENU} focus="cols" scroll={0} legend={MENU_LEGEND} />,
  },
  {
    name: 'Menu, as a sheet over a picture',
    draw: () => (
      <>
        <Photo />
        <div class="k-layer">
          <div class="k-scrim" />
          <div class="k-sheet" style={{ left: '280px', animation: 'none' }}>
            <MenuView
              menu={FRAME_MENU}
              focus="rating"
              scroll={0}
              legend={MENU_LEGEND}
              counter={[2, 6]}
            />
          </div>
        </div>
      </>
    ),
  },
  {
    name: 'List of choices',
    draw: () => (
      <>
        <MenuView menu={PLAY_MENU} focus="cols" scroll={0} legend={MENU_LEGEND} />
        <div class="k-layer">
          <div class="k-scrim" style={{ animation: 'none' }} />
          <div class="k-sheet" style={{ left: '360px', animation: 'none' }}>
            <MenuView
              menu={CHOICES_MENU}
              focus="choice:2"
              scroll={0}
              counter={[3, 3]}
              legend={[
                { cap: 'ok', label: 'SET' },
                { cap: 'back', label: 'CANCEL' },
              ]}
            />
          </div>
        </div>
      </>
    ),
  },
  {
    name: 'Question that erases',
    draw: () => (
      <>
        <Photo />
        <div class="k-layer">
          <div class="k-scrim" style={{ animation: 'none' }} />
          <div class="k-dialog" style={{ animation: 'none' }}>
            <QuestionView question={ERASE} focus={2} />
          </div>
        </div>
      </>
    ),
  },
  {
    name: 'Question',
    draw: () => (
      <>
        <Photo />
        <div class="k-layer">
          <div class="k-scrim" style={{ animation: 'none' }} />
          <div class="k-dialog" style={{ animation: 'none' }}>
            <QuestionView question={QUESTION} focus={0} />
          </div>
        </div>
      </>
    ),
  },
  {
    name: 'Picture: a photo and its facts',
    draw: () => (
      <>
        <Photo />
        <PictureView picture={PICTURE} />
      </>
    ),
  },
  {
    name: 'Legend over a picture, and a Notice',
    draw: () => (
      <>
        <Photo />
        <LegendChips legend={PICTURE_LEGEND} corner="bottom-right" />
        <div class="k-notice" style={{ animation: 'none' }}>
          C1 SET TO KODACHROME 64
        </div>
      </>
    ),
  },
];

function Shown(props: { theme: ThemeId; children: JSX.Element }) {
  return (
    <Fit>
      <ThemedScreen theme={props.theme} accent={SWATCHES[DEFAULT_ACCENTS.play]}>
        {props.children}
      </ThemedScreen>
    </Fit>
  );
}

export default function KitGallery() {
  return (
    <SiteFrame class="design-page">
      <main class="design-frame touch-manipulation mx-auto max-w-[1520px] px-[12px] py-[16px] text-[#ddd]">
        <h1 class="mb-[6px] text-[26px] font-semibold">Design kit</h1>
        <p class="mb-[20px] opacity-70">Each term a screen declares, drawn by each theme.</p>
        <For each={TERMS}>
          {(term) => (
            <section class="mb-[36px]">
              <h2 class="mb-[10px] text-[19px] font-semibold">{term.name}</h2>
              <div class="grid grid-cols-1 gap-[14px] md:grid-cols-2">
                <For each={THEME_ORDER}>
                  {(theme) => (
                    <figure class="m-0 min-w-0">
                      <figcaption class="mb-[6px] text-[14px] tracking-[0.12em] opacity-70">
                        {THEMES[theme].name}
                      </figcaption>
                      <Shown theme={theme}>{term.draw()}</Shown>
                    </figure>
                  )}
                </For>
              </div>
            </section>
          )}
        </For>
      </main>
    </SiteFrame>
  );
}
