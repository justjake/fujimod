/* THIS FRAME: the frame's tools in a drawer risen over the screen it came
   from, the photo still in view above it. The engine decides what each tool
   does; touch resolves the drawer's tools, stars and scope by the data
   attributes the kit draws. */
import { DrawerView, type Tool } from '../../../design/kit/drawer';
import type { Legend, Menu } from '../../../design/kit/terms';
import { ThemedScreen } from '../../../design/kit/theme';
import { DEFAULT_ACCENTS, SWATCHES, type ThemeId } from '../../../design/themes';

import { Html } from './parts';

export interface FrameModel {
  view: 'frame';
  /** The theme the screen is drawn in. */
  theme: ThemeId;
  /** The screen behind, as the engine draws it. */
  behind: string;
  /** THIS FRAME, or THIS CLIP on a movie. */
  title: string;
  tools: Tool[];
  focus: number;
  /** The frame's stars, while RATING's stars are open. */
  rating?: number;
  /** FRAME or GROUP, when the frame belongs to a burst. */
  scope?: Menu['scope'];
}

const nothing = () => {};

function legendFor(model: FrameModel): Legend {
  if (model.rating !== undefined) {
    return [
      { cap: 'left-right', label: 'RATE' },
      { cap: 'ok', label: 'DONE' },
    ];
  }
  return [
    { cap: 'left-right', label: 'MOVE' },
    { cap: 'ok', label: 'USE' },
    { cap: 'up', label: 'CLOSE' },
    ...(model.scope ? [{ cap: 'fn' as const, label: 'GROUP' }] : []),
  ];
}

export function FrameView(props: { model: FrameModel }) {
  return (
    <>
      <Html html={props.model.behind} />
      <div class="abs" data-t="lower" style={{ inset: 0 }} />
      <ThemedScreen
        theme={props.model.theme}
        accent={SWATCHES[DEFAULT_ACCENTS.play]}
        class="pb-frame"
      >
        <DrawerView
          title={props.model.title}
          scope={props.model.scope}
          tools={props.model.tools}
          focus={props.model.focus}
          rating={props.model.rating}
          legend={legendFor(props.model)}
          tap={nothing}
          tapStar={nothing}
        />
      </ThemedScreen>
    </>
  );
}
