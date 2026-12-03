/* The pieces playback's screens are drawn from. Touch finds rows and the
   shade outside a popup by their data attributes, so the pieces keep them. */
/** One row of a list: its label and, on the right, its value and chevron. */
export interface ViewRow {
  label: string;
  value?: string;
  cls?: string;
  dim?: boolean;
  noChev?: boolean;
  /** The choice in effect, in a list of choices. */
  check?: boolean;
}

/** Markup a screen still takes from the engine as HTML, such as the screen
 * behind a popup, until that screen is a component too. */
export function Html(props: { html: string }) {
  return <div style={{ display: 'contents' }} innerHTML={props.html} />;
}

/** One entry of a sectioned list, placed at `y` in its scrolling content. */
export type SecEntry = { sec: string; y: number } | { row: ViewRow; i: number; y: number };

/** The plain backdrop a screen is drawn on. */
export function Canvas() {
  return <div class="abs bgcanvas" style={{ inset: 0 }} />;
}
