import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';
import { ReleasePersonalNote } from './ReleasePersonalNote';

test.each(['0.3.0', 'v0.3.1'])('thanks the camera contributors and CI donors on %s', (version) => {
  const host = document.createElement('div');
  const dispose = render(
    () => (
      <ReleasePersonalNote
        data={{
          current: { version, publishedAt: '2026-12-16T18:00:00Z', notes: '' },
          past: [],
          personalNote: { daysSinceFirstRelease: 0, contributorCount: 0, contributorNames: [] },
        }}
      />
    ),
    host,
  );
  try {
    expect(host.querySelector('time')?.dateTime).toBe('2026-12-16');
    expect(host.textContent).toContain('X-E2 and X-E2S');
    expect([...host.querySelectorAll('a')].map((a) => a.textContent)).toEqual([
      'Christopher',
      'Shane',
      '@immanuel-lam',
      '@mrk1987',
      '@PhilippMolitor',
      'Twitter',
      'Instagram',
      'Buy me a coffee',
    ]);
    expect(host.querySelector('a[href*="discord.com/users/"]')).toBeNull();
    expect(host.querySelector('.note-signature')?.textContent).toContain('Jake');
  } finally {
    dispose();
  }
});

test('renders the note’s date, elapsed days, and names in the credits hover list', () => {
  const host = document.createElement('div');
  const dispose = render(
    () => (
      <ReleasePersonalNote
        data={{
          current: { version: 'v0.2.6', publishedAt: '2026-04-02T00:05:00Z', notes: '' },
          past: [],
          personalNote: {
            daysSinceFirstRelease: 23,
            contributorCount: 2,
            contributorNames: ['Ada Example', '@zoe'],
          },
        }}
      />
    ),
    host,
  );
  try {
    expect(host.querySelector('article time')?.textContent).toBe('November 20, 2026');
    expect(host.querySelector('time')?.dateTime).toBe('2026-11-20');
    expect(host.textContent).toContain('23 days');
    expect(host.textContent).toContain('2 contributors');
    expect(
      [...host.querySelectorAll('a[href="/credits"]')].map((link) => link.textContent),
    ).toEqual(['everyone!', 'All credits →']);
    expect(host.querySelector('.note-names[role="region"]')?.getAttribute('tabindex')).toBe('0');
    expect(
      [...host.querySelectorAll('.note-names > span')].map((name) => name.textContent),
    ).toEqual(['Ada Example', '@zoe']);
  } finally {
    dispose();
  }
});

test('shows the under construction note until a release newer than 0.0.1 is published', () => {
  const host = document.createElement('div');
  const dispose = render(
    () => (
      <ReleasePersonalNote
        data={{
          current: { version: '0.0.1', publishedAt: '2026-10-27T18:58:45Z', notes: '' },
          past: [],
          personalNote: { daysSinceFirstRelease: 0, contributorCount: 0, contributorNames: [] },
        }}
      />
    ),
    host,
  );
  try {
    expect(host.querySelector('article time')?.textContent).toBe('November 18, 2026');
    expect(host.textContent).toContain('Under construction!');
    expect(host.textContent).toContain('Thanks for your patience,');
    expect(host.textContent).not.toContain('second version');
  } finally {
    dispose();
  }
});
