export const fluidKitRoot = '/docs/fluid-kit/';
export const fluidKitUpstream = 'https://fluidkit.mogilnikov.dev';

type Example = {
  caseId: string | undefined;
  title: string;
  component: string;
  preview: string;
};

type Section = {
  id: string;
  title: string;
  examples: readonly Example[];
};

type Page = {
  slug: string;
  title: string;
  sections: readonly Section[];
  api: readonly { name: string; component: string }[];
};

const example = (
  caseId: string | undefined,
  title: string,
  component: string,
  preview: string,
): Example => ({
  caseId,
  title,
  component,
  preview,
});

export const fluidKitPages: readonly Page[] = [
  {
    slug: 'blur',
    title: 'Liquid Blur',
    sections: [
      {
        id: 'classes',
        title: 'Glass variants',
        examples: [
          example(
            'blur-variants',
            'Clear, tinted, interactive',
            'fluid-glass',
            'tinted-clear-and-plain-glass',
          ),
        ],
      },
      {
        id: 'groups',
        title: 'Glass groups',
        examples: [
          example('blur-dock', 'Group: split and dock', 'fluid-blob', 'when-blobs-join'),
          example('blur-drops', 'Group: drops', 'fluid-blob', 'drag-a-drop-into-the-pill'),
          example(
            undefined,
            'Glass Group in Focal',
            'fluid-glass',
            'two-children-sharing-one-surface',
          ),
        ],
      },
    ],
    api: [
      { name: 'Glass and Glass Group', component: 'fluid-glass' },
      { name: 'Blob geometry', component: 'fluid-blob' },
      { name: 'Material', component: 'material' },
    ],
  },
  {
    slug: 'indicator',
    title: 'Indicator',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(
            'indicator-tabs',
            'Tabs',
            'fluid-indicator',
            'segmented-tabs-with-a-moving-thumb',
          ),
        ],
      },
    ],
    api: [{ name: 'Indicator', component: 'fluid-indicator' }],
  },
  {
    slug: 'drag',
    title: 'Drag',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(
            'drag-snap',
            'Snap points',
            'fluid-drag',
            'a-sheet-dragged-between-its-snap-points',
          ),
          example('drag-sheet', 'Sheet with a list', 'fluid-drag', 'a-sheet-with-a-list-inside'),
          example(undefined, 'Drag by the handle', 'fluid-drag', 'a-card-dragged-by-its-grabber'),
        ],
      },
    ],
    api: [{ name: 'Drag', component: 'fluid-drag' }],
  },
  {
    slug: 'morph',
    title: 'Morph',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example('morph-corner', 'Corner menu', 'fluid-morph', 'a-button-unfolding-into-a-panel'),
        ],
      },
    ],
    api: [{ name: 'Morph', component: 'fluid-morph' }],
  },
  {
    slug: 'layout',
    title: 'Layout',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [
          example(
            'layout-list',
            'List rows settling into place',
            'fluid-layout',
            'list-rows-settling-into-place',
          ),
        ],
      },
    ],
    api: [{ name: 'Layout', component: 'fluid-layout' }],
  },
  {
    slug: 'lift',
    title: 'Lift',
    sections: [
      {
        id: 'examples',
        title: 'Examples',
        examples: [example('lift-below', 'Menu below', 'fluid-lift', 'a-card-lifting-its-menu')],
      },
    ],
    api: [{ name: 'Lift', component: 'fluid-lift' }],
  },
  {
    slug: 'motion',
    title: 'Motion',
    sections: [
      {
        id: 'springs',
        title: 'Springs',
        examples: [
          example(
            'motion-curve',
            'Spring curves',
            'fluid-motion',
            'springs-settling-on-their-targets',
          ),
        ],
      },
    ],
    api: [{ name: 'Motion and springs', component: 'fluid-motion' }],
  },
];

export const fluidKitPagePath = (slug: string) => fluidKitRoot + slug + '/';

export const fluidKitPageAt = (path: string) =>
  fluidKitPages.find((page) => fluidKitPagePath(page.slug) === path);
