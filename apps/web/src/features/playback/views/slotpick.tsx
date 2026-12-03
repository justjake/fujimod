/* SAVE "<recipe>": choose the custom slot a recipe is saved to. */
import { Show } from 'solid-js';

import { Html, KeyAction, Pg, Rows, ScrollPane, Title, type ViewRow } from './parts';

export interface SlotPickModel {
  view: 'slotpick';
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** The panel; absent when there is no recipe to save. */
  panel: {
    recipe: string;
    rows: readonly ViewRow[];
    cur: number;
    scroll: number;
    /** How far the list moved since the last frame. */
    dy: number;
    slide: boolean;
  } | null;
}

export function SlotPickView(props: { model: SlotPickModel }) {
  return (
    <>
      <Html html={props.model.behind} />
      <Show when={props.model.panel}>{(m) => <SlotPanel m={m()} />}</Show>
    </>
  );
}

function SlotPanel(props: { m: NonNullable<SlotPickModel['panel']> }) {
  const m = () => props.m;
  return (
    <>
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(0,0,0,.45)' }} />
      <div
        class="abs panel side popup"
        style={{
          right: 0,
          top: 0,
          width: '440px',
          height: '480px',
          background: 'rgba(27,27,27,.97)',
          'border-left': '1px solid #2c2c2c',
        }}
      >
        <Title right={<Pg a={m().cur + 1} b={m().rows.length} />}>
          {`SAVE "${m().recipe.toUpperCase()}"`}
        </Title>
        <ScrollPane width={440} height={388} scroll={m().scroll} dy={m().dy}>
          <Rows rows={m().rows} cur={m().cur} size={22} slide={m().slide} />
        </ScrollPane>
        <div
          class="pfoot"
          style={{
            position: 'absolute',
            left: 0,
            bottom: 0,
            width: '440px',
            height: '44px',
            background: '#111',
            display: 'flex',
            'align-items': 'center',
            gap: '18px',
            padding: '0 18px',
            'box-sizing': 'border-box',
            'font-size': '17px',
            color: '#ccc',
          }}
        >
          <KeyAction cap="OK">SAVE TO SLOT</KeyAction>
          <KeyAction cap="◀ / BACK" end>
            CANCEL
          </KeyAction>
        </div>
      </div>
    </>
  );
}
