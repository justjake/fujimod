import { For, Show } from 'solid-js';
import { ManualFeatureLink } from './ManualFeatureLink';
import { releaseData, releaseDate } from '../release-data';
import type { SiteReleaseData } from '../site-releases';
import { personalNoteDate } from '../personal-note';
import './release-personal-note.css';

const credits = '/credits';
const manual = '/docs/manual/';

function newerThan(version: string, than: string): boolean {
  const parts = (text: string) => text.replace(/^v/, '').split('.').map(Number);
  const [a, b] = [parts(version), parts(than)];
  for (let index = 0; index < Math.max(a.length, b.length); ++index)
    if ((a[index] ?? 0) !== (b[index] ?? 0)) return (a[index] ?? 0) > (b[index] ?? 0);
  return false;
}

function Signature(props: { closing?: string }) {
  return (
    <p class="note-signature">
      <Show when={props.closing}>
        {props.closing}
        <br />
      </Show>
      Jake
      <span class="note-socials">
        <a href="https://twitter.com/jitl">Twitter</a>
        <a href="https://instagram.com/_jitl">Instagram</a>
        <a href="https://buymeacoffee.com/jitl">Buy me a coffee</a>
      </span>
    </p>
  );
}

function UnderConstruction() {
  return (
    <article class="release-personal-note" aria-label="A note from Jake">
      <time datetime="2026-11-18">November 18, 2026</time>
      <p>Under construction!</p>
      <p>I’m working to get a new release out pronto.</p>
      <Signature closing="Thanks for your patience," />
    </article>
  );
}

export function ReleasePersonalNote(props: { data?: SiteReleaseData }) {
  const data = () => props.data ?? releaseData();
  const version = () => data().current?.version ?? '0.0.1';
  return (
    <Show when={!newerThan('0.3.0', version())} fallback={<PreviousNote data={data()} />}>
      <article class="release-personal-note" aria-label="A note from Jake">
        <time datetime="2026-12-16">December 16, 2026</time>
        <p>
          We’re expanding the release set to include the X-E2 and X-E2S today thanks to contributors{' '}
          <a href="https://github.com/chris-rudmin">Christopher</a> and{' '}
          <a href="https://github.com/shanecranor">Shane</a>.
        </p>
        <p>
          We’re having some growing pains as we work on support for the rest of Fujifilm’s camera
          lineup. We couldn’t do it without <a href="https://immanuellam.dev">@immanuel-lam</a>,{' '}
          <a href="https://github.com/mrk1987">@mrk1987</a>, and{' '}
          <a href="https://github.com/PhilippMolitor">@PhilippMolitor</a>, who lend us their
          machines to build and test Fujimod.
        </p>
        <Signature />
      </article>
    </Show>
  );
}

function PreviousNote(props: { data: SiteReleaseData }) {
  const note = () => props.data.personalNote;
  return (
    <Show
      when={newerThan(props.data.current?.version ?? '0.0.1', '0.0.1')}
      fallback={<UnderConstruction />}
    >
      <article class="release-personal-note" aria-label="A note from Jake">
        <time datetime={personalNoteDate}>
          {releaseDate.format(new Date(`${personalNoteDate}T12:00:00-05:00`))}
        </time>
        <p>
          Today we’re releasing the second version of Fujimod, a firmware modification that unlocks
          the full potential of your Fujifilm camera.
        </p>
        <p>
          It’s an early look at how we’ll make Fujimod the best camera firmware in the world: packed
          with creative tools, configured with a slick menu interface on top of files you can back
          up and share, fully documented in our <a href={manual}>manual</a>, and engineered for{' '}
          <a href="/safety">rapid AI development while keeping your camera safe</a>.
        </p>
        <p>
          I built the first version alone. In the {note().daysSinceFirstRelease} days since,{' '}
          <b>I</b> became <b>we</b>: {note().contributorCount} contributors joined the{' '}
          <a href="https://discord.gg/jWvFPakw7X">Fujihack.org Discord</a> to add features, test
          changes and bring Fujimod to new cameras. Thank you,{' '}
          <span class="note-hover">
            <a
              href={credits}
              onClick={(event) => {
                const pointerType = event instanceof PointerEvent ? event.pointerType : '';
                const touchClick =
                  pointerType === 'touch' ||
                  (event.detail > 0 && matchMedia('(hover: none)').matches);
                if (touchClick) {
                  event.preventDefault();
                  event.currentTarget.focus();
                }
              }}
            >
              everyone!
            </a>
            <span class="note-popover note-people">
              <b>Contributors</b>
              <span class="note-names" role="region" aria-label="Contributors" tabindex={0}>
                <For each={note().contributorNames}>{(name) => <span>{name}</span>}</For>
              </span>
              <a class="note-credits" href={credits}>
                All credits →
              </a>
            </span>
          </span>{' '}
          Special thanks to <a href="https://github.com/heytchap">heytchap</a> for turning the X70
          into a mini X100VI-plus with film simulations like{' '}
          <ManualFeatureLink page="film-effects" row="NEGATIVE">
            COLOR NEGATIVE
          </ManualFeatureLink>{' '}
          and effects like{' '}
          <ManualFeatureLink
            page="grain-effect-and-clarity"
            row="GRAIN EFFECT"
            card="film_grain_graininess_item"
          >
            GRAIN
          </ManualFeatureLink>
          ,{' '}
          <ManualFeatureLink page="color" row="COLOR CHROME EFFECT">
            COLOR CHROME FX
          </ManualFeatureLink>
          ,{' '}
          <ManualFeatureLink page="grain-effect-and-clarity" row="CLARITY">
            CLARITY
          </ManualFeatureLink>{' '}
          and even{' '}
          <ManualFeatureLink page="film-effects" row="HALATION" card="halation_strength_item">
            HALATION
          </ManualFeatureLink>
          ; and <a href="https://www.instagram.com/jody_hinterleitner">jody</a> and an anonymous
          tester for early feedback that pushed us further.
        </p>
        <p>
          Next we’re maturing the platform: more cameras, and nightly releases delivered by our{' '}
          <ManualFeatureLink page="check-for-updates" row="CHECK FOR UPDATES">
            Wi-Fi update system
          </ManualFeatureLink>
          .
        </p>
        <p>
          Run it from your <a href="/#download">SD card</a> without changing your camera’s firmware,
          or <a href="/#software">try it in your browser</a> first.{' '}
          <a href="https://discord.gg/jWvFPakw7X">Join us on Discord</a> to report bugs, request
          features or help build it.
        </p>
        <Signature closing="Yours truly," />
      </article>
    </Show>
  );
}
