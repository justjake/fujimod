/* A Question: the camera's layout, a title bar in the accent color, a light
   message plate and the answers as buttons. The safe answer has the focus
   when it opens. */
import { For, createSignal } from 'solid-js';

import { LegendBar } from './pieces';
import type { Screen, Screens } from './screens';
import type { Legend, Question } from './terms';

const LEGEND: Legend = [
  { cap: 'left-right', label: 'CHOOSE' },
  { cap: 'ok', label: 'OK' },
  { cap: 'back', label: 'CANCEL' },
];

export function QuestionView(props: { question: Question; focus: number }) {
  return (
    <div class="k-question k-panel">
      <div class="k-question-title">{props.question.title}</div>
      <div class="k-question-message">{props.question.message}</div>
      <div class="k-answers">
        <For each={props.question.answers}>
          {(answer, i) => (
            <div
              class="k-answer"
              data-focus={i() === props.focus ? '' : undefined}
              data-destroys={answer.destroys ? '' : undefined}
            >
              {answer.label}
            </div>
          )}
        </For>
      </div>
      <LegendBar legend={LEGEND} />
    </div>
  );
}

/** ◀▶ choose an answer, OK gives it, BACK gives the safe one. */
export function questionScreen(screens: Screens, question: Question): Screen {
  const [focus, setFocus] = createSignal(question.safe);
  const answer = (index: number) => {
    screens.pop();
    question.answers[index].run();
  };
  return {
    presentation: 'dialog',
    legend: () => LEGEND,
    key: (key) => {
      if (key === 'left' || key === 'right') {
        const next = focus() + (key === 'right' ? 1 : -1);
        setFocus(Math.max(0, Math.min(question.answers.length - 1, next)));
        return true;
      }
      if (key === 'ok') {
        answer(focus());
        return true;
      }
      if (key === 'back') {
        answer(question.safe);
        return true;
      }
      return false;
    },
    view: () => <QuestionView question={question} focus={focus()} />,
  };
}
