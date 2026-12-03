/* ERASE: what OK erases for the photo or group, over the screen it came
 * from. */
import { Html, KeyAction, Rows, type ViewRow } from './parts';

export interface EraseModel {
  view: 'erase';
  /** The screen behind, as the engine draws it. */
  behind: string;
  info: string;
  rows: readonly ViewRow[];
  cur: number;
  slide: boolean;
}

export function EraseView(props: { model: EraseModel }) {
  const m = () => props.model;
  const top = () => Math.max(18, 228 - (48 + m().rows.length * 57 + 44) / 2);
  return (
    <>
      <Html html={m().behind} />
      <div class="abs shade" data-t="out" style={{ inset: 0, background: 'rgba(0,0,0,.55)' }} />
      <div
        class="abs panel popup"
        style={{
          left: '96px',
          top: `${top()}px`,
          width: '528px',
          background: '#1b1b1b',
          border: '1px solid #3a3a3a',
          'border-radius': '6px',
          overflow: 'hidden',
        }}
      >
        <div class="title" style={{ position: 'relative' }}>
          <div class="t">ERASE</div>
          <span style={{ 'font-size': '18px', color: '#a0a0a0' }}>{m().info}</span>
        </div>
        <Rows rows={m().rows} cur={m().cur} size={23} slide={m().slide} />
        <div
          style={{
            height: '44px',
            display: 'flex',
            'align-items': 'center',
            gap: '22px',
            padding: '0 20px',
            'font-size': '18px',
            color: '#ccc',
          }}
        >
          <KeyAction cap="OK">CONFIRM</KeyAction>
          <KeyAction cap="BACK" end>
            CANCEL
          </KeyAction>
        </div>
      </div>
      <div
        class="abs ov ov-sm"
        style={{
          left: '40px',
          top: '444px',
          width: '640px',
          'font-size': '17px',
          color: '#e4e4e4',
          'text-align': 'center',
        }}
      >
        Short ERASE marks a reject · ERASE REJECTS deletes them.
      </div>
    </>
  );
}
