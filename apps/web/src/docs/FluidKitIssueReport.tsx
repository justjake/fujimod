import { Show, createSignal } from 'solid-js';
import webPackage from '../../package.json' with { type: 'json' };
import type { CaseMeta } from './fluid-kit-cases';
import {
  fluidKitUpstreamRevision,
  fluidKitUpstreamVersion,
} from './fluid-kit-guide-copy.generated.ts';
import type { FocalPreview } from './sdk-data';

type PlaygroundSpeed = 1 | 0.25 | 0.1;

type Props = {
  caseMeta: CaseMeta;
  packageTitle: string;
  component: string;
  preview?: FocalPreview;
  speed: PlaygroundSpeed;
  nextStep: () => string | undefined;
  frame: () => HTMLIFrameElement | undefined;
};

function describeTheme(doc: Document | undefined): string {
  if (!doc) return 'unavailable';
  const root = doc.documentElement;
  const scheme = doc.defaultView?.getComputedStyle(root).colorScheme || 'default';
  return `data-theme=${root.dataset.theme ?? 'unset'}, color-scheme=${scheme}, root-class=${root.className || 'none'}`;
}

function speedLabel(speed: PlaygroundSpeed): string {
  if (speed === 1) return 'Real time (1×)';
  if (speed === 0.25) return 'Slow (0.25×)';
  return 'Slower (0.1×)';
}

export function buildFluidKitIssueReport(props: Props): string {
  const frame = props.frame();
  const frameDocument = frame?.contentDocument ?? undefined;
  const darkPreference =
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-color-scheme: dark)').matches;
  const visualViewport = window.visualViewport;
  const caseMeta = props.caseMeta;
  const nextStep = props.nextStep();
  const previewSize = props.preview
    ? `${props.preview.width}×${props.preview.height} source px; ${frame?.clientWidth ?? 0}×${frame?.clientHeight ?? 0} CSS px on page`
    : 'unavailable';

  return [
    'Fluid Kit playground issue report',
    `Case: ${caseMeta.title} (${caseMeta.id})`,
    `Package: ${props.packageTitle} (${caseMeta.pkg})`,
    `Preview: ${props.component}/${props.preview?.slug ?? 'unavailable'}`,
    `Tags: ${caseMeta.tags.join(', ') || 'none'}`,
    `Expected behavior: ${caseMeta.expect}`,
    `Next step: ${nextStep ?? (caseMeta.steps.length ? 'unavailable (no native step control)' : 'none (no scripted steps)')}`,
    `All scripted steps: ${caseMeta.steps.join(' → ') || 'none'}`,
    `Speed: ${speedLabel(props.speed)}`,
    `Theme: system=${darkPreference ? 'dark' : 'light'}; page=${describeTheme(document)}; preview=${describeTheme(frameDocument)}`,
    `Viewport: ${window.innerWidth}×${window.innerHeight} CSS px; visual=${visualViewport ? `${Math.round(visualViewport.width)}×${Math.round(visualViewport.height)} CSS px` : 'unavailable'}; screen=${window.screen.width}×${window.screen.height}; DPR=${window.devicePixelRatio}`,
    `Preview viewport: ${previewSize}`,
    `Version: fujimod-web ${webPackage.version}; Fluid Kit core ${fluidKitUpstreamVersion} at ${fluidKitUpstreamRevision}`,
    `Context: ${window.location.href}`,
    `Browser: ${navigator.userAgent}`,
  ].join('\n');
}

export function FluidKitIssueReport(props: Props) {
  const [status, setStatus] = createSignal('');
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(buildFluidKitIssueReport(props));
      setStatus('Issue report copied.');
    } catch {
      setStatus('Copy failed.');
    }
  };

  return (
    <div class="fluid-kit-speed fluid-kit-issue-report" role="group" aria-label="Issue report">
      <button type="button" onClick={copy}>
        Copy issue report
      </button>
      <Show when={status()}>{(message) => <span role="status">{message()}</span>}</Show>
    </div>
  );
}
