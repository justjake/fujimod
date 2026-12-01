// Coordinates are logical pixels in the native preview, independent of the iframe's display size.
function steps(...targets: readonly (readonly [label: string, x: number, y: number])[]) {
  return {
    labels: targets.map(([label]) => label),
    tapPoints: targets.map(([, x, y]) => [x, y] as const),
  };
}

export const tapStepTargets = {
  'blur-scroll': steps(['Scroll down', 155, 303], ['Scroll up', 285, 303]),
  'blur-edge': steps(['To the end', 155, 303], ['To the start', 285, 303]),
  'blur-clipped': steps(['Move', 171, 278], ['Back', 269, 278]),
  'indicator-tabs': steps(['Releases', 220, 88], ['Audience', 330, 88], ['Overview', 110, 88]),
  'indicator-grow': steps(['New mail', 167, 149], ['Read all', 273, 149]),
  'layout-list': steps(['Add', 110, 40], ['Remove', 224, 40], ['Shuffle', 338, 40]),
  'layout-interrupt': steps(['Add twice', 160, 40], ['Shuffle twice', 280, 40]),
  'layout-grid': steps(['Warm', 220, 48], ['Cool', 304, 48], ['All', 136, 48]),
  'layout-scroll': steps(
    ['Scroll', 110, 384],
    ['Add at top', 212, 384],
    ['Remove first', 326, 384],
  ),
  'layout-glass': steps(['Add', 172, 140], ['Add', 172, 140], ['Remove', 268, 140]),
  'motion-turn': steps(['Add, send down', 200, 140]),
};
