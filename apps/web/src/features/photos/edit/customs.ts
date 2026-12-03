/* The camera's custom settings, C1 to C7, as the editor reads and writes
   them: SAVE TO C… in a frame's CUSTOM SETTINGS replaces one. */
import { createSignal } from 'solid-js';

import { CARD_RECIPES, type SavedRecipe } from './develop/model';
import type { CustomSlot } from '../playback/types';

export interface CustomSettings {
  saved: () => readonly SavedRecipe[];
  /** Saves a custom setting in its slot, replacing what was there. */
  save: (recipe: SavedRecipe) => void;
  find: (slot: CustomSlot) => SavedRecipe | undefined;
}

export function createCustomSettings(): CustomSettings {
  const [saved, setSaved] = createSignal<readonly SavedRecipe[]>(
    CARD_RECIPES.map((r) => ({ ...r, recipe: { ...r.recipe } })),
  );
  return {
    saved,
    save: (recipe) =>
      setSaved((list) =>
        [...list.filter((r) => r.slot !== recipe.slot), recipe].sort((a, b) =>
          a.slot.localeCompare(b.slot),
        ),
      ),
    find: (slot) => saved().find((r) => r.slot === slot),
  };
}
