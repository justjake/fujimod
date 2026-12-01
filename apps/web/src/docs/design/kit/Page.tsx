/* /docs/design/kit/: every term of the kit in every theme, each in the room
   it is drawn in. A screen that needs something these cannot say adds a term
   here rather than drawing its own. */
import { For } from 'solid-js';
import type { JSX } from '@solidjs/web';

import { MenuView } from '../../../design/kit/menu';
import { LegendChips } from '../../../design/kit/pieces';
import { QuestionView } from '../../../design/kit/question';
import type { Legend, Menu, Question } from '../../../design/kit/terms';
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

const ERASE_MENU: Menu = {
  title: 'ERASE',
  sections: [
    {
      items: [
        {
          term: 'action',
          id: 'all',
          label: 'ERASE THIS FRAME',
          detail: 'JPEG+RAW · NO UNDO',
          follows: 'destroys',
          run: nothing,
        },
        {
          term: 'action',
          id: 'jpeg',
          label: 'ERASE JPEG ONLY',
          detail: 'KEEP RAW',
          follows: 'done',
          run: nothing,
        },
        { term: 'action', id: 'cancel', label: 'CANCEL', follows: 'done', run: nothing },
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

const QUESTION: Question = {
  title: 'SAVE CUSTOM SETTINGS',
  message: 'C1 holds "Kodachrome 64".\nReplace it with "Classic Negative"?',
  answers: [
    { label: 'CANCEL', run: nothing },
    { label: 'REPLACE', destroys: true, run: nothing },
  ],
  safe: 0,
};

const MENU_LEGEND: Legend = [
  { cap: 'left-right', label: 'CHANGE' },
  { cap: 'ok', label: 'OPEN' },
  { cap: 'back', label: 'BACK' },
];

const PICTURE_LEGEND: Legend = [
  { cap: 'q', label: 'ACTIONS' },
  { cap: 'ael', label: 'PICK' },
];

function Photo() {
  return (
    <img src={PHOTO} alt="" class="absolute inset-0 size-full object-cover" draggable={false} />
  );
}

const TERMS: { name: string; draw: () => JSX.Element }[] = [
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
    name: 'Menu of actions, as a dialog',
    draw: () => (
      <>
        <Photo />
        <div class="k-layer">
          <div class="k-scrim" style={{ animation: 'none' }} />
          <div class="k-dialog k-panel" style={{ width: '528px', animation: 'none' }}>
            <MenuView
              menu={ERASE_MENU}
              focus="cancel"
              scroll={0}
              note="100-0378 · 37 MB"
              fit
              legend={[
                { cap: 'ok', label: 'CONFIRM' },
                { cap: 'back', label: 'CANCEL' },
              ]}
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
