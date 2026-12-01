import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import JSON5 from 'json5';

type GuideSection = { id: string; title: string; content: string };
type Guide = { intro: string; sections: readonly GuideSection[] };

const slugs = ['layout', 'motion', 'core', 'text', 'morph', 'indicator', 'edge', 'drag', 'blur', 'lift'];
const fluidKitRoot = '/docs/fluid-kit/';
const localRoutes = new Set([...slugs, 'playground']);
const sourceRevision = 'fb77c28fceb06e9ecfbcfbd7aee856c3705e37e2';
const args = process.argv.slice(2);
const check = args.includes('--check');
const positional = args.filter((arg) => arg !== '--check');
const sourceRoot = positional[0];
const outputPath = positional[1] ?? 'src/docs/fluid-kit-guide-copy.generated.ts';
if (!sourceRoot) {
  throw new Error('Usage: node scripts/import-fluid-kit-guides.ts [--check] UPSTREAM_ROOT [OUTPUT]');
}

function markdownFromMdx(input: string, slug: string): string {
  const fencedCode: string[] = [];
  const inlineCode: string[] = [];
  let text = input
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/```[^\n]*\n[\s\S]*?```/g, (block) => {
      const index = fencedCode.push(block) - 1;
      return `@@FENCED_CODE_${index}@@`;
    })
    .replace(/<a\s+href="([^"]+)"\s*>([\s\S]*?)<\/a>/g, '[$2]($1)')
    .replace(/<code>([\s\S]*?)<\/code>/g, '`$1`')
    .replace(/(`+)([\s\S]*?)\1/g, (_match, ticks: string, code: string) => {
      const index = inlineCode.push(`${ticks}${code}${ticks}`) - 1;
      return `@@INLINE_CODE_${index}@@`;
    });

  text = text
    .replace(/<Only\s+([^>]+)>/g, (_match, framework: string) => `\n\n**Upstream example (${framework.trim()}).**\n\n`)
    .replace(/<Fragment\s+slot="([^"]+)"\s*>/g, (_match, framework: string) => `\n\n**Upstream example (${framework}).**\n\n`)
    .replace(/<Install\s+pkg="([^"]+)"\s*\/>/g, 'Install `$1`.')
    .replace(/<Question\s+q="([^"]+)"\s*>/g, '\n\n### $1\n\n')
    .replace(/<Cell\s+title="([^"]+)"\s*>/g, '\n\n### $1\n\n')
    .replace(/<\/?(?:Rows|Row|Cell|Faq|Question|Only|Fragment|Steps|Step)\b[^>]*>/g, '');
  // Remove MDX component blocks, including nested components, while leaving
  // their surrounding explanatory Markdown intact.
  const componentBlock = /<([A-Z][A-Za-z0-9.]*)\b[^>]*>[\s\S]*?<\/\1>/;
  while (componentBlock.test(text)) text = text.replace(componentBlock, '');
  text = text
    .replace(/<([A-Z][A-Za-z0-9.]*)\b[^>]*\/\s*>/g, '')
    .replace(/<[^>]+>/g, '')
    .replace(/\]\(\/(?:\.\.\/)*([a-z-]+)(#[^)]+)?\)/g, (match, target: string, anchor: string | undefined) =>
      localRoutes.has(target) ? `](${fluidKitRoot}${target}/${anchor ?? ''})` : match,
    )
    .replace(/\]\(#([^)]+)\)/g, `](${fluidKitRoot}${slug}/#$1)`);

  return text
    .split('\n')
    .map((line) => line.trimEnd())
    .join('\n')
    .replace(/[ \t]+\n/g, '\n')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
    .replace(/@@INLINE_CODE_(\d+)@@/g, (_match, index: string) => inlineCode[Number(index)]!)
    .replace(/@@FENCED_CODE_(\d+)@@/g, (_match, index: string) => fencedCode[Number(index)]!);
}

function introFromFrontmatter(source: string, slug: string): string {
  const frontmatter = /^---\r?\n([\s\S]*?)\r?\n---/m.exec(source)?.[1];
  assert.ok(frontmatter, 'missing frontmatter');
  const value = /^intro:\s*("(?:\\.|[^"\\])*"|'[^']*')\s*$/m.exec(frontmatter)?.[1];
  assert.ok(value, 'missing quoted intro');
  const intro = value.startsWith('"') ? (JSON.parse(value) as string) : value.slice(1, -1);
  return markdownFromMdx(intro, slug);
}

// Native props, enums and initializers for these topics live in fluid-kit-pages.ts.
// Keep upstream anchors and runnable example sources while presenting the C API.
const nativeReference: Readonly<Record<string, readonly string[]>> = {
  blur: ['classes', 'customize', 'colors', 'theming', 'press', 'groups', 'components'],
  drag: ['examples'],
  edge: ['examples', 'options', 'how'],
  morph: ['top-layer'],
  motion: ['start', 'css'],
};

function sectionsFromMdx(source: string, slug: string): GuideSection[] {
  const sections: GuideSection[] = [];
  const sectionPattern = /<Section\s+id="([^"]+)"\s+title="([^"]+)"([^>]*)>([\s\S]*?)<\/Section>/g;
  for (const match of source.matchAll(sectionPattern)) {
    const content = nativeReference[slug]?.includes(match[1]!) ? '' : markdownFromMdx(match[4] ?? '', slug);
    sections.push({ id: match[1]!, title: match[2]!, content });
  }
  return sections;
}

async function expandAccessibilityGrid(source: string, upstreamRoot: string): Promise<string> {
  const astro = await readFile(resolve(upstreamRoot, 'apps/docs/src/components/docs/A11yGrid.astro'), 'utf8');
  const literal = /^const a11y = (\[[\s\S]*?^\]) as const;/m.exec(astro)?.[1];
  assert.ok(literal, 'Missing Fluid Kit accessibility data');
  const settings = JSON5.parse<[string, string, string][]>(literal);
  return source.replace('<A11yGrid />', () =>
    settings.map(([, title, body]) => `**${title}.** ${body}`).join('\n\n'));
}

type ExampleTab = { label: string; code: string };

function exampleSources(mdx: string): Record<string, ExampleTab[]> {
  const labels = new Map(Object.entries({
    html: 'HTML', js: 'TS', react: 'React', vue: 'Vue', svelte: 'Svelte', css: 'CSS',
  }));
  const examples: Record<string, ExampleTab[]> = {};
  for (const [, body] of mdx.matchAll(/<Example>([\s\S]*?)<\/Example>/g)) {
    const kind = /^\s*<\w+Example kind="([^"]+)" \/>/.exec(body!)?.[1];
    assert.ok(kind && !(kind in examples), 'missing or duplicate example kind');
    const tabs = [];
    for (const [, slot, fragment] of body!.matchAll(/<Fragment slot="([^"]+)">([\s\S]*?)<\/Fragment>/g)) {
      const label = labels.get(slot!);
      const code = /^\s*```[^\n]+\n([\s\S]*?)\n```\s*$/.exec(fragment!)?.[1];
      assert.ok(label && code, `unsupported source slot in ${kind}: ${slot}`);
      tabs.push({ label, code });
    }
    assert.ok(tabs.length, `no source tabs in ${kind}`);
    examples[kind] = tabs;
  }
  return examples;
}

async function main() {
  const upstreamRoot = resolve(sourceRoot);
  const actualRevision = execFileSync('git', ['-C', upstreamRoot, 'rev-parse', 'HEAD'], {
    encoding: 'utf8',
  }).trim();
  assert.equal(actualRevision, sourceRevision, 'upstream checkout is not the pinned source revision');
  const corePackage: unknown = JSON.parse(
    await readFile(resolve(upstreamRoot, 'packages/core/package.json'), 'utf8'),
  );
  assert.ok(typeof corePackage === 'object' && corePackage !== null && 'version' in corePackage);
  const upstreamVersion = corePackage.version;
  assert.equal(typeof upstreamVersion, 'string', 'missing Fluid Kit core version');
  const guides: Record<string, Guide> = {};
  const examples: Record<string, Record<string, ExampleTab[]>> = {};
  for (const slug of slugs) {
    const mdx = await readFile(resolve(upstreamRoot, `apps/docs/src/content/docs/${slug}.mdx`), 'utf8');
    examples[slug] = exampleSources(mdx);
    const source = slug === 'blur' ? await expandAccessibilityGrid(mdx, upstreamRoot) : mdx;
    guides[slug] = { intro: introFromFrontmatter(source, slug), sections: sectionsFromMdx(source, slug) };
  }

  const generated = `// Imported from Fluid Kit's MIT-licensed documentation at ${sourceRevision}.\n// Copyright (c) 2026 Mikhail Mogilnikov. See third_party/fluid-kit/LICENSE.\n// Generated by scripts/import-fluid-kit-guides.ts; do not edit by hand.\nexport const fluidKitUpstreamVersion = ${JSON.stringify(upstreamVersion)};\nexport const fluidKitUpstreamRevision = ${JSON.stringify(sourceRevision)};\nexport const fluidKitGuideCopy = ${JSON.stringify(guides, null, 2)} as const;\nexport const fluidKitExampleSources = ${JSON.stringify(examples, null, 2)} as const;\n`;
  if (check) {
    const { fluidKitPages } = await import('../src/docs/fluid-kit-pages.ts');
    const { fluidKitExampleSources } = await import('../src/docs/fluid-kit-guide-copy.generated.ts');
    const current = await readFile(resolve(outputPath), 'utf8');
    assert.equal(current, generated, 'generated guide copy differs from pinned upstream MDX');
    let verifiedSections = 0;
    for (const slug of slugs) {
      const source = guides[slug]!;
      const page = fluidKitPages.find((candidate) => candidate.slug === slug);
      assert.ok(page, `comparison page missing for ${slug}`);
      const attached = page.sections.flatMap((section) =>
        (section.examples ?? []).flatMap((example) => example.sourceTabs ? [example.sourceTabs] : []));
      const expectedTabs = Object.values(fluidKitExampleSources[slug as keyof typeof fluidKitExampleSources]);
      assert.equal(attached.length, expectedTabs.length, `${slug} example source count`);
      for (const tabs of expectedTabs) {
        assert.ok(attached.includes(tabs), `${slug} example source is missing from its guide`);
      }
      assert.equal(page.intro, source.intro, `${slug} intro is not separate from its sections`);
      assert.deepEqual(
        page.sections.map((section) => section.id),
        source.sections.map((section) => section.id),
        `${slug} section order differs from upstream`,
      );
      const sectionIds = new Set(page.sections.map((section) => section.id));
      for (const markdown of [source.intro, ...source.sections.map((section) => section.content)]) {
        for (const [, target] of markdown.matchAll(/\]\(([^)]+)\)/g)) {
          if (target.startsWith('http:') || target.startsWith('https:')) continue;
          const route = /^\/docs\/fluid-kit\/([^/]+)\/(?:#(.+))?$/.exec(target);
          assert.ok(route, `${slug} has unresolved upstream link ${target}`);
          const targetSections =
            route[1] === slug
              ? [...sectionIds]
              : fluidKitPages
                  .find((candidate) => candidate.slug === route[1])
                  ?.sections.map((section) => section.id);
          if (route[2]) assert.ok(targetSections?.includes(route[2]), `${slug} has missing anchor ${target}`);
        }
      }
      for (const section of source.sections) {
        const rendered: (typeof page.sections)[number] | undefined = page.sections.find(
          (candidate) => candidate.id === section.id,
        );
        assert.ok(rendered, `${slug} is missing upstream section ${section.id}`);
        assert.ok(rendered.title === section.title, `${slug} section title differs for ${section.id}`);
        assert.equal(rendered.upstreamContent, section.content, `${slug} narrative differs for ${section.id}`);
        if (nativeReference[slug]?.includes(section.id)) {
          assert.ok(rendered.content, `${slug}/${section.id} is missing its C reference`);
        }
        verifiedSections++;
      }
    }
    console.log(`Verified ${slugs.length} introductions and ${verifiedSections} sections against ${sourceRevision}.`);
  } else {
    await writeFile(resolve(outputPath), generated);
    console.log(`Imported narrative for ${slugs.length} guides into ${outputPath}.`);
  }
}

await main();
