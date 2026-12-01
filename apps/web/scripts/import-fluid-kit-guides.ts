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

function sectionsFromMdx(source: string, slug: string): GuideSection[] {
  const sections: GuideSection[] = [];
  const sectionPattern = /<Section\s+id="([^"]+)"\s+title="([^"]+)"([^>]*)>([\s\S]*?)<\/Section>/g;
  for (const match of source.matchAll(sectionPattern)) {
    const content = markdownFromMdx(match[4] ?? '', slug);
    sections.push({ id: match[1]!, title: match[2]!, content });
  }
  return sections;
}

// These four widgets have reader-facing content of their own. Import their
// literals and captions alongside the MDX that places them on the page.
async function expandBlurReferences(source: string, upstreamRoot: string): Promise<string> {
  const component = (name: string) =>
    readFile(resolve(upstreamRoot, 'apps/docs/src/components/docs', name + '.astro'), 'utf8');
  function data<T>(astro: string, variable: string): T {
    const declaration = new RegExp('^const ' + variable + ' = (\\[[\\s\\S]*?^\\])(?: as const)?;', 'm');
    const literal = declaration.exec(astro)?.[1];
    assert.ok(literal, `Missing Fluid Kit ${variable} reference data`);
    return JSON5.parse<T>(literal);
  }
  const [vars, a11y, classes, groups] = await Promise.all(
    ['VarTable', 'A11yGrid', 'ClassTiles', 'GroupTiles'].map(component),
  );
  const variableGroups = data<{ group: string; items: [string, string, string][] }[]>(vars!, 'vars');
  const variables = variableGroups.map(({ group, items }) => [
    '### ' + group, '', '| Variable | Default | Description |', '| --- | --- | --- |',
    ...items.map(([name, value, what]) => `| \`${name}\` | \`${value}\` | ${what} |`),
  ].join('\n'));
  const settings = data<[string, string, string][]>(a11y!, 'a11y');
  const tiles = data<{ name: string; text: string }[]>(classes!, 'classes');
  const captions = [...groups!.matchAll(/<div class="cell">\s*<b>([^<]+)<\/b>([\s\S]*?)<\/div>/g)];
  assert.ok(captions.length, 'Missing group tile captions');
  return source
    .replace('<VarTable />', () => variables.join('\n\n'))
    .replace('<A11yGrid />', () => settings.map(([, title, body]) => `**${title}.** ${body}`).join('\n\n'))
    .replace('<ClassTiles />', () => tiles.map(({ name, text }) => `**\`${name}\`.** ${text}`).join('\n\n'))
    .replace('<GroupTiles />', () => captions.map(([, title, body]) =>
      `**${title}.** ${body!.trim().replace(/\s+/g, ' ')}`).join('\n\n'));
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
    const source = slug === 'blur' ? await expandBlurReferences(mdx, upstreamRoot) : mdx;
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
        verifiedSections++;
      }
    }
    console.log(`Verified ${slugs.length} introductions and ${verifiedSections} section narratives against ${sourceRevision}.`);
  } else {
    await writeFile(resolve(outputPath), generated);
    console.log(`Imported narrative for ${slugs.length} guides into ${outputPath}.`);
  }
}

await main();
