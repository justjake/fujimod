/* Playback's screens as components. The engine keeps the logic, the
   transitions between screens and the touch handling: it builds a screen's
   model and mounts its component into the screen's view. A screen not yet
   listed here is still built as HTML by the engine. */
import { Match, Switch } from 'solid-js';
import { render } from '@solidjs/web';

import { EraseView, type EraseModel } from './erase';

/** A screen the engine can mount as a component. */
export type ViewModel = EraseModel;
export type ComponentView = ViewModel['view'];

const COMPONENT_VIEWS: readonly string[] = ['erase'] satisfies ComponentView[];
export const isComponentView = (view: string): view is ComponentView =>
  COMPONENT_VIEWS.includes(view);

const as = <V extends ComponentView>(model: ViewModel, view: V) =>
  model.view === view ? (model as Extract<ViewModel, { view: V }>) : undefined;

function ViewFor(props: { model: ViewModel }) {
  return (
    <Switch>
      <Match when={as(props.model, 'erase')}>{(m) => <EraseView model={m()} />}</Match>
    </Switch>
  );
}

/** Mounts a screen into its view; the returned function unmounts it. */
export function mountView(el: HTMLElement, model: ViewModel): () => void {
  return render(() => <ViewFor model={model} />, el);
}
