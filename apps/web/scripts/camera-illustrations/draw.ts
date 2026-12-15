import { readFileSync } from 'node:fs';
import { bodies } from '../../src/ui/camera-views/front.ts';
import { group } from '../../src/ui/camera-views/geometry.ts';

export const drawingStyle = readFileSync(
  new URL('../../src/ui/camera-views/strokes.css', import.meta.url),
  'utf8',
);
const strokes = drawingStyle
  .split('.camera-drawing [data-active]')[0]
  .replace(/\.camera-drawing(?=\s*\{)/g, 'svg')
  .replaceAll('.camera-drawing ', '')
  .replace(/\s*([{}:;])\s*/g, '$1')
  .replaceAll(';}', '}')
  .replaceAll('}', '}\n');
const style = `
${strokes}@media(max-width:255px){
 .micro{display:none}
 .out{stroke-width:1.16}
 .mid{stroke-width:.84}
 .thin{stroke-width:.6}
 .shade{stroke-width:.75}
}
@media(max-width:155px){
 .sm{display:none}
 .out{stroke-width:1.5}
 .mid{stroke-width:1;stroke:#b4b4b9}
 .shade{stroke-width:.9;stroke:#8e8e93}
 .light{stroke-width:1}
 .thin{stroke-width:.78}
 .need{stroke-width:1.25}
}
@media(max-width:90px){
 .out{stroke-width:2}
 .mid{stroke-width:1.55}
 .shade{stroke-width:1.3}
 .need{stroke-width:1.8}
}`;
/** A common canvas and ground line keep the relative body sizes intact. */
export function* cameraIllustrations() {
  for (const [model, width, height, , axis, draw] of bodies) {
    const body = group((174 - width) / 2, 121 - height, draw(model, width, height, axis));
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 174 126" width="1044" height="756" role="img" aria-label="Fujifilm ${model}">
<title>Fujifilm ${model}</title>
<style>${style}</style>
${body.replace(/(\d+\.\d{3})\d+/g, '$1').replaceAll('><', '>\n<')}
</svg>\n`;
    yield { model, filename: model.replaceAll(' ', '-') + '.generated.svg', svg };
  }
}
