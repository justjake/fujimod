/* A Question, drawn as the camera draws a confirmation: a title band (red
   when an answer destroys something), the message on a light plate edged in
   the title's color, and the answers stacked as full-width buttons. The safe
   answer has the focus when it opens. */
import { For, createSignal } from 'solid-js';
import type { JSX } from '@solidjs/web';

import type { Screen, Screens } from './screens';
import type { Question } from './terms';

export function QuestionView(props: {
  question: Question;
  /** What the message is about, drawn under it: the frames to be erased. */
  detail?: JSX.Element;
  focus: number;
  /** A tap on an answer. */
  tap?: (index: number) => void;
  /** Answers that cannot be given now. */
  dim?: (index: number) => boolean;
}) {
  const destroys = () => props.question.answers.some((answer) => answer.destroys);
  return (
    <div class="k-question" data-destroys={destroys() ? '' : undefined}>
      <div class="k-question-title">{props.question.title}</div>
      <div class="k-question-message">{props.question.message}</div>
      {props.detail ? <div class="k-question-detail">{props.detail}</div> : null}
      <div class="k-answers">
        <For each={props.question.answers}>
          {(answer, i) => (
            <div
              class="k-answer"
              data-i={i()}
              data-focus={i() === props.focus ? '' : undefined}
              data-dim={props.dim?.(i()) ? '' : undefined}
              onClick={() => props.tap?.(i())}
            >
              {answer.label}
            </div>
          )}
        </For>
      </div>
    </div>
  );
}

/** ▲▼ (or ◀▶) choose an answer, OK or a tap gives it, BACK gives the safe
 * one. */
export function questionScreen(screens: Screens, question: Question): Screen {
  const [focus, setFocus] = createSignal(question.safe);
  const answer = (index: number) => {
    screens.pop();
    question.answers[index].run();
  };
  const move = (by: 1 | -1) =>
    setFocus(Math.max(0, Math.min(question.answers.length - 1, focus() + by)));
  return {
    presentation: 'dialog',
    legend: () => [],
    key: (key) => {
      if (key === 'up' || key === 'left') {
        move(-1);
        return true;
      }
      if (key === 'down' || key === 'right') {
        move(1);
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
    view: () => <QuestionView question={question} focus={focus()} tap={answer} />,
  };
}
