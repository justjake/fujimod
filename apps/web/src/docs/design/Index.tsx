import { SiteFrame } from '../../ui/SiteFrame';

/** Interactive design studies. */
const PROTOTYPES = [
  {
    path: '/docs/design/app/',
    name: 'Companion app',
    summary: 'Try the iPhone prototype for remote shooting, photo review and custom settings.',
  },
  {
    path: '/docs/design/kit/',
    name: 'Design kit',
    summary: 'Each term a screen declares, drawn by each theme.',
  },
  {
    path: '/docs/design/custom-settings-layers/',
    name: 'Custom settings layers',
    summary:
      'Stack recipes, change which settings they control and assign them to buttons, dials and switches.',
  },
  {
    path: '/docs/design/custom-settings-editor/',
    name: 'Custom settings editor',
    summary: 'Edit a custom setting over live view, with the film editor over it.',
  },
];

/** /docs/design/: the screen prototypes. */
export default function DesignIndex() {
  return (
    <SiteFrame class="design-index">
      <main class="mx-auto max-w-[720px] px-4 py-8">
        <h1 class="mb-6 text-[28px] font-semibold">Design</h1>
        <ul class="flex flex-col gap-4">
          {PROTOTYPES.map((p) => (
            <li>
              <a class="text-[19px] font-semibold underline" href={p.path}>
                {p.name}
              </a>
              <p class="opacity-70">{p.summary}</p>
            </li>
          ))}
        </ul>
      </main>
    </SiteFrame>
  );
}
