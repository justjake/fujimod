// @vitest-environment jsdom
import { createSignal, flush } from 'solid-js';
import { expect, test } from 'vite-plus/test';

import { menuScreen } from './menu';
import { questionScreen } from './question';
import { createScreens, type Screen } from './screens';
import type { Menu } from './terms';

const blank: Screen = {
  presentation: 'page',
  view: () => null,
  key: () => false,
  legend: () => [],
};

test('a menu screen moves the focus, steps a setting, and opens its choices', () => {
  const [gridSize, setGrid] = createSignal(1);
  let grid = 1;
  const ran: string[] = [];
  const declare = (): Menu => ({
    title: 'PLAYBACK MENU',
    sections: [
      {
        items: [
          { term: 'fact', label: 'PHOTOS', value: '378' },
          {
            term: 'setting',
            id: 'grid',
            label: 'GRID SIZE',
            value: { kind: 'steps', steps: [3, 4, 6], index: gridSize() },
            set: (next) => {
              grid = next as number;
              setGrid(grid);
            },
          },
          {
            term: 'action',
            id: 'slides',
            label: 'SLIDE SHOW',
            follows: 'opens',
            run: () => ran.push('slides'),
          },
        ],
      },
    ],
  });
  const screens = createScreens((s) => menuScreen({ screens: s, declare }));
  /* A Fact is read, never focused. */
  expect(
    screens
      .top()
      .legend()
      .map((e) => e.label),
  ).toContain('CHANGE');
  const press = (key: Parameters<typeof screens.press>[0]) => {
    screens.press(key);
    flush();
  };
  press('right');
  expect(grid).toBe(2);
  press('right');
  expect(grid).toBe(2);
  press('ok');
  expect(screens.stack()).toHaveLength(2);
  press('up');
  press('ok');
  expect(grid).toBe(1);
  expect(screens.stack()).toHaveLength(1);
  press('down');
  press('ok');
  expect(ran).toEqual(['slides']);
});

test('a question starts on its safe answer and BACK gives it', () => {
  const answers: string[] = [];
  const screens = createScreens(() => blank);
  screens.push(
    questionScreen(screens, {
      title: 'SAVE CUSTOM SETTINGS',
      message: 'Replace C1?',
      answers: [
        { label: 'CANCEL', run: () => answers.push('cancel') },
        { label: 'REPLACE', destroys: true, run: () => answers.push('replace') },
      ],
      safe: 0,
    }),
  );
  flush();
  screens.press('back');
  flush();
  expect(answers).toEqual(['cancel']);
  expect(screens.stack()).toHaveLength(1);
});
