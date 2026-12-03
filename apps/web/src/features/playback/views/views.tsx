/* Playback's screens as components. The engine keeps the logic, the
   transitions between screens and the touch handling: it builds a screen's
   model and mounts its component into the screen's view. A screen not yet
   listed here is still built as HTML by the engine. */
import { Match, Switch } from 'solid-js';
import { render } from '@solidjs/web';

import { ActionsView, type ActionsModel } from './actions';
import { CompareView, type CompareModel } from './compare';
import { EraseView, type EraseModel } from './erase';
import { LibView, type LibModel } from './lib';
import { PickerView, type PickerModel } from './picker';
import { PurgeView, type PurgeModel } from './purge';
import { QPageView, type QPageModel } from './qpage';
import { RejectsView, type RejectsModel } from './rejects';
import { SlotPickView, type SlotPickModel } from './slotpick';
import { SingleView, type SingleModel } from './single';
import { StackView, type StackModel } from './stack';
import { ZoomView, type ZoomModel } from './zoom';

/** A screen the engine can mount as a component. */
export type ViewModel =
  | CompareModel
  | PickerModel
  | RejectsModel
  | EraseModel
  | PurgeModel
  | QPageModel
  | SlotPickModel
  | StackModel
  | ActionsModel
  | ZoomModel
  | SingleModel
  | LibModel;
export type ComponentView = ViewModel['view'];

const as = <V extends ComponentView>(model: ViewModel, view: V) =>
  model.view === view ? (model as Extract<ViewModel, { view: V }>) : undefined;

function ViewFor(props: { model: ViewModel }) {
  return (
    <Switch>
      <Match when={as(props.model, 'compare')}>{(m) => <CompareView model={m()} />}</Match>
      <Match when={as(props.model, 'picker')}>{(m) => <PickerView model={m()} />}</Match>
      <Match when={as(props.model, 'rejects')}>{(m) => <RejectsView model={m()} />}</Match>
      <Match when={as(props.model, 'erase')}>{(m) => <EraseView model={m()} />}</Match>
      <Match when={as(props.model, 'purge')}>{(m) => <PurgeView model={m()} />}</Match>
      <Match when={as(props.model, 'qpage')}>{(m) => <QPageView model={m()} />}</Match>
      <Match when={as(props.model, 'slotpick')}>{(m) => <SlotPickView model={m()} />}</Match>
      <Match when={as(props.model, 'stack')}>{(m) => <StackView model={m()} />}</Match>
      <Match when={as(props.model, 'actions')}>{(m) => <ActionsView model={m()} />}</Match>
      <Match when={as(props.model, 'zoom')}>{(m) => <ZoomView model={m()} />}</Match>
      <Match when={as(props.model, 'single')}>{(m) => <SingleView model={m()} />}</Match>
      <Match when={as(props.model, 'lib')}>{(m) => <LibView model={m()} />}</Match>
    </Switch>
  );
}

/** Mounts a screen into its view; the returned function unmounts it. */
export function mountView(el: HTMLElement, model: ViewModel): () => void {
  return render(() => <ViewFor model={model} />, el);
}
