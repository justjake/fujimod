import type { FocalComponent } from './sdk-data.ts';

const primitives = new Set([
  'artwork',
  'caret',
  'changed-dot',
  'checkbox',
  'checkmark',
  'custom',
  'drop-shadow',
  'floating-chevron',
  'focus-bar',
  'grid',
  'image',
  'inline-text',
  'material',
  'monogram',
  'pointer',
  'row-card',
  'scroll-arrow',
  'switch',
  'theme-assets',
  'value',
  'vector-icon',
]);
const reference = new Set(['action-kind', 'components']);
export function focalGroups(coreComponents: readonly FocalComponent[]) {
  return [
    {
      id: 'primitives',
      title: 'Primitives',
      example: 'material',
      description: 'Drawing and layout building blocks for your own controls.',
      components: coreComponents.filter((component) => primitives.has(component.slug)),
    },
    {
      id: 'compositions',
      title: 'Compositions',
      example: 'fly-out-picker',
      description: 'Controls and screens that combine layout, drawing, focus, and input.',
      components: coreComponents.filter(
        (component) => !primitives.has(component.slug) && !reference.has(component.slug),
      ),
    },
    {
      id: 'shared-api',
      title: 'Shared API',
      components: coreComponents.filter((component) => reference.has(component.slug)),
    },
  ].filter((group) => group.components.length);
}
