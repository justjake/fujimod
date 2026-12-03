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
  ASPECTS,
  RAW_OPTIONS,
  RECIPE_SETTINGS,
  fmtStep,
  type SettingGroupId,
} from './develop/model';
import { fno } from '../playback/sample-card';
import type { Photo } from '../playback/types';
import { isFullFrame, photoUrl, type Edit } from './edit';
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
            { term: 'fact', label: 'PUSH/PULL', value: RAW_OPTIONS[0].values[edit.push] },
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

/** What acting on one of a shot's versions needs. */
export interface VersionContext {
  screens: Screens;
  photo: Photo;
  library: Library;
  /** Opens the editor on the shot. */
  edit: () => void;
  /** After a version is erased or its changes discarded. */
  erased?: () => void;
}

function makeCover(c: VersionContext, v: Version) {
  if (v.kind === 'unsaved') {
    c.screens.notify('SAVE THIS VERSION TO MAKE IT THE COVER');
    return;
  }
  c.library.setCover(c.photo, v.number);
  c.screens.notify(`${versionName(v)} IS THE COVER`);
}

function erase(c: VersionContext, v: Version) {
  const list = c.library.versions(c.photo);
  c.screens.push(
    questionScreen(c.screens, {
      title: v.kind === 'unsaved' ? 'DISCARD CHANGES' : 'ERASE VERSION',
      message:
        v.kind === 'unsaved'
          ? `${fno(c.photo)} · ${versionName(v)}\nGoes back to ${versionName(list[list.length - 2] ?? v)}.`
          : `${fno(c.photo)} · ${versionName(v)}\nThe RAW and other versions stay.`,
      answers: [
        { label: 'CANCEL', run: () => {} },
        {
          label: v.kind === 'unsaved' ? 'DISCARD' : 'ERASE',
          destroys: true,
          run: () => {
            if (v.kind === 'unsaved') c.library.change(c.photo, c.library.baseline(c.photo));
            else c.library.erase(c.photo, v.number);
            c.erased?.();
          },
        },
      ],
      safe: 0,
    }),
  );
}

/** Q on a version: THIS VERSION. In single view it is the first of Q's
 * scopes, over THIS FRAME: turning the front dial toward FRAME (or GROUP)
 * closes it, and an action closes both. */
export function versionSheet(
  c: VersionContext,
  v: Version,
  scope?: { group: boolean; closeFrame: () => void; toGroup: () => void },
): Screen {
  const { screens, photo, library } = c;
  const close = () => {
    screens.pop();
    scope?.closeFrame();
  };
  const sheet = menuScreen({
    screens,
    presentation: 'sheet',
    declare: () => ({
      title: scope ? 'THIS VERSION' : `${fno(photo)} · ${versionName(v)}`,
      scope: scope
        ? {
            names: ['VERSION', 'FRAME', ...(scope.group ? ['GROUP'] : [])],
            index: 0,
            set: (i) => {
              if (i === 0) return;
              screens.pop();
              if (i === 2) scope.toGroup();
            },
          }
        : undefined,
      sections: [
        {
          title: scope ? versionName(v) : undefined,
          items: [
            {
              term: 'action',
              id: 'edit',
              label: v.kind === 'unsaved' ? 'CONTINUE EDITING' : 'EDIT FROM THIS VERSION',
              follows: 'opens',
              run: () => {
                close();
                library.change(photo, v.edit);
                c.edit();
              },
            },
            {
              term: 'action',
              id: 'cover',
              label: 'MAKE COVER',
              follows: 'done',
              disabled: v.kind === 'unsaved' || v.number === library.cover(photo).number,
              run: () => {
                close();
                makeCover(c, v);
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
                close();
                erase(c, v);
              },
            },
          ],
        },
      ],
    }),
  });
  /* As wide as THIS FRAME, which it scopes with; Fn, which turned the
     frame's tools to the version, turns them back. */
  return {
    ...sheet,
    width: 440,
    key: (key) => {
      if (key === 'fn' && scope) {
        screens.pop();
        return true;
      }
      return sheet.key(key);
    },
  };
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

  const c: VersionContext = {
    screens,
    photo,
    library,
    edit: o.edit,
    erased: () => {
      if (list().length < 2) screens.pop();
      else move(0);
    },
  };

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
      } else if (key === 'fn' && v) makeCover(c, v);
      else if (key === 'q' && v) screens.push(versionSheet(c, v));
      else if (key === 'erase' && v && v.kind !== 'as-shot') erase(c, v);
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
