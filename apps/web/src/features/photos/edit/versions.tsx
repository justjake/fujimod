/* A shot's versions side by side, as the stack view shows a group's frames:
   AS SHOT, each saved JPEG and the unsaved one. OK shows a version in single
   view; Fn makes it the cover; Q acts on it. */
import { For, Show, createSignal, onCleanup } from 'solid-js';

import { menuScreen } from '../../../design/kit/menu';
import { EditedDot, LegendBar } from '../../../design/kit/pieces';
import { questionScreen } from '../../../design/kit/question';
import type { Screen, Screens } from '../../../design/kit/screens';
import type { Item, Legend } from '../../../design/kit/terms';
import {
  RECIPE_SETTINGS,
  fmtStep,
  type SettingGroupId,
} from '../../../docs/design/custom-settings-editor/model';
import { fno } from '../playback/sample-card';
import type { Photo } from '../playback/types';
import { ASPECTS, PUSH_STEPS, isFullFrame, photoUrl, type Edit } from './edit';
import type { Library, Version } from './library';
import { FILM_CATALOG } from './picture';
import { onVersionImage, versionImage } from './render';
import { versionName } from './shown';
import './versions.css';

const COLUMNS = 4;

export interface VersionsOptions {
  screens: Screens;
  photo: Photo;
  library: Library;
  /** Shows a version in single view. */
  show: (index: number) => void;
  /** Opens the editor on the shot. */
  edit: () => void;
}

const GROUPS: { id: SettingGroupId; name: string }[] = [
  { id: 'light', name: 'LIGHT' },
  { id: 'color', name: 'COLOR' },
  { id: 'detail', name: 'DETAIL' },
  { id: 'effects', name: 'EFFECTS' },
];

/** A version's recipe, to read. */
function recipeScreen(screens: Screens, title: string, edit: Edit): Screen {
  const valueOf = (id: string) => {
    const setting = RECIPE_SETTINGS.find((s) => s.id === id);
    const index = edit.recipe[id] ?? 0;
    if (!setting) return '';
    return setting.kind === 'slider'
      ? fmtStep(setting.steps[index])
      : (setting.choices[index]?.name ?? '');
  };
  const crop = edit.crop;
  return menuScreen({
    screens,
    presentation: 'sheet',
    declare: () => ({
      title,
      sections: [
        {
          items: [
            {
              term: 'fact',
              label: 'FILM SIMULATION',
              value: FILM_CATALOG.find((f) => f.id === edit.film)?.name ?? '',
            },
            { term: 'fact', label: 'PUSH/PULL', value: PUSH_STEPS[edit.push] },
            {
              term: 'fact',
              label: 'CROP',
              value: isFullFrame(crop)
                ? 'NONE'
                : `${ASPECTS.find((a) => a.id === crop.aspect)?.name ?? ''}${crop.angle ? ` · ${crop.angle}°` : ''}`,
            },
          ],
        },
        ...GROUPS.map((g) => ({
          title: g.name,
          items: RECIPE_SETTINGS.filter((s) => s.group === g.id).map((s): Item => ({
            term: 'fact',
            label: s.name,
            value: valueOf(s.id),
          })),
        })),
      ],
    }),
  });
}

export function versionsScreen(o: VersionsOptions): Screen {
  const { screens, photo, library } = o;
  const list = () => library.versions(photo);
  const cover = () => library.cover(photo).number;
  const [at, setAt] = createSignal(
    Math.max(
      0,
      list().findIndex((v) => v.number === cover()),
    ),
  );
  const current = (): Version | undefined => list()[Math.min(at(), list().length - 1)];
  const move = (by: number) => setAt((i) => Math.max(0, Math.min(list().length - 1, i + by)));

  const makeCover = (v: Version) => {
    if (v.kind === 'unsaved') {
      screens.notify('SAVE THIS VERSION TO MAKE IT THE COVER');
      return;
    }
    library.setCover(photo, v.number);
    screens.notify(`${versionName(v)} IS THE COVER`);
  };

  const erase = (v: Version) =>
    screens.push(
      questionScreen(screens, {
        title: v.kind === 'unsaved' ? 'DISCARD CHANGES' : 'ERASE VERSION',
        message:
          v.kind === 'unsaved'
            ? `${fno(photo)} · ${versionName(v)}\nGoes back to ${versionName(list()[list().length - 2] ?? v)}.`
            : `${fno(photo)} · ${versionName(v)}\nThe RAW and other versions stay.`,
        answers: [
          { label: 'CANCEL', run: () => {} },
          {
            label: v.kind === 'unsaved' ? 'DISCARD' : 'ERASE',
            destroys: true,
            run: () => {
              if (v.kind === 'unsaved') library.change(photo, library.baseline(photo));
              else library.erase(photo, v.number);
              if (list().length < 2) screens.pop();
              else move(0);
            },
          },
        ],
        safe: 0,
      }),
    );

  const actions = (v: Version): Screen =>
    menuScreen({
      screens,
      presentation: 'sheet',
      declare: () => ({
        title: `${fno(photo)} · ${versionName(v)}`,
        sections: [
          {
            items: [
              {
                term: 'action',
                id: 'edit',
                label: v.kind === 'unsaved' ? 'CONTINUE EDITING' : 'EDIT FROM THIS VERSION',
                follows: 'opens',
                run: () => {
                  screens.pop();
                  library.change(photo, v.edit);
                  o.edit();
                },
              },
              {
                term: 'action',
                id: 'cover',
                label: 'MAKE COVER',
                follows: 'done',
                disabled: v.kind === 'unsaved' || v.number === cover(),
                run: () => {
                  screens.pop();
                  makeCover(v);
                },
              },
              {
                term: 'action',
                id: 'recipe',
                label: 'SHOW RECIPE',
                follows: 'opens',
                run: () => screens.push(recipeScreen(screens, versionName(v), v.edit)),
              },
              {
                term: 'action',
                id: 'erase',
                label: v.kind === 'unsaved' ? 'DISCARD CHANGES' : 'ERASE VERSION',
                follows: 'destroys',
                disabled: v.kind === 'as-shot',
                run: () => {
                  screens.pop();
                  erase(v);
                },
              },
            ],
          },
        ],
      }),
    });

  const legend = (): Legend => [
    { cap: 'ok', label: 'SHOW' },
    { cap: 'fn', label: 'COVER' },
    { cap: 'q', label: 'VERSION' },
    { cap: 'erase', label: 'ERASE' },
  ];

  return {
    presentation: 'page',
    legend,
    key: (key) => {
      const v = current();
      if (key === 'left' || key === 'rear-') move(-1);
      else if (key === 'right' || key === 'rear+') move(1);
      else if (key === 'up') move(-COLUMNS);
      else if (key === 'down') move(COLUMNS);
      else if (key === 'ok' && v) {
        screens.pop();
        o.show(at());
      } else if (key === 'fn' && v) makeCover(v);
      else if (key === 'q' && v) screens.push(actions(v));
      else if (key === 'erase' && v && v.kind !== 'as-shot') erase(v);
      else return false;
      return true;
    },
    view: () => {
      /* A version's picture shows once it is made. */
      const [made, setMade] = createSignal(0);
      onCleanup(onVersionImage(() => setMade((n) => n + 1)));
      const pictureOf = (v: Version) => {
        made();
        return v.kind === 'as-shot'
          ? photoUrl(photo)
          : (versionImage(photo, v.edit) ?? photoUrl(photo));
      };
      return (
        <div class="k-menu versions" data-testid="versions">
          <div class="k-title">
            <span class="k-title-text">{fno(photo)} · VERSIONS</span>
            <span class="k-counter">
              <b>{at() + 1}</b>
              <i>/{list().length}</i>
            </span>
          </div>
          <div class="versions-grid">
            <For each={list()}>
              {(v, i) => (
                <div
                  class="versions-cell"
                  onClick={() => {
                    if (at() === i()) {
                      screens.pop();
                      o.show(i());
                    } else setAt(i());
                  }}
                >
                  <div class="versions-picture">
                    <img src={pictureOf(v)} alt="" draggable={false} />
                  </div>
                  <span class="versions-name">
                    {versionName(v)}
                    <Show when={v.kind === 'unsaved'}>
                      <EditedDot />
                    </Show>
                  </span>
                  <Show when={v.number === cover() && v.kind !== 'unsaved'}>
                    <span class="versions-cover">COVER</span>
                  </Show>
                  <Show when={at() === i()}>
                    <div class="k-ring" />
                  </Show>
                </div>
              )}
            </For>
          </div>
          <LegendBar legend={legend()} send={screens.press} />
        </div>
      );
    },
  };
}
