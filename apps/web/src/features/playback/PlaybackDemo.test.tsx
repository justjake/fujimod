// @vitest-environment jsdom
import { flush } from 'solid-js';
import { render } from '@solidjs/web';
import { expect, test } from 'vite-plus/test';
import { THEMES, THEME_ORDER } from '../../design/themes';
import { PlaybackDemo } from './PlaybackDemo';
import { PlaybackEngine } from './engine';

/** The engine mounts its first screen once the page has settled. */
const settled = () => new Promise<void>((done) => queueMicrotask(done));

test('PlaybackEngine keeps fullscreen and library order aligned in BOTTOM and TOP modes', () => {
  const engine = new PlaybackEngine(96);
  expect(engine.M.length).toBe(4);
  expect(engine.M.map((s) => s.items.length)).toEqual([4, 3, 4, 8]);
  expect(engine.S.order).toBe('BOTTOM');

  const bottomGrid = engine.libFlat().map((it) => engine.itemPhoto(it).no);
  const bottomNav = engine.navList().map((it) => engine.itemPhoto(it).no);
  expect(bottomNav).toEqual(bottomGrid);

  engine.setGridSetting('order', 'TOP');
  const topGrid = engine.libFlat().map((it) => engine.itemPhoto(it).no);
  const topNav = engine.navList().map((it) => engine.itemPhoto(it).no);
  expect(topNav).toEqual(topGrid);
  expect(topGrid).toEqual([...bottomGrid].reverse());
});

test('PlaybackEngine burst boundaries, zoom ladder, and consistent MENU/OK actions', () => {
  const engine = new PlaybackEngine(96);
  // Step onto the 5-frame otter burst
  engine.press('right');
  expect(engine.st.inGroup).toBeNull();
  expect(engine.st.photo?.group).toBeTruthy();

  // MENU/OK on collapsed burst raises THIS FRAME (never the burst grid); Fn turns to the group
  engine.press('ok');
  expect(engine.st.view).toBe('frame');
  engine.press('fn');
  expect(engine.st.view).toBe('actions');
  engine.press('back');
  expect(engine.st.view).toBe('single');

  // ▲ opens burst strip; ◀ at frame 0 stops at edge instead of wrapping
  engine.press('up');
  expect(engine.st.inGroup).toBeTruthy();
  const firstNo = engine.st.photo?.no;
  engine.press('left');
  expect(engine.st.photo?.no).toBe(firstNo);

  // MENU/OK inside burst also raises THIS FRAME, never jumps to Settings Menu
  engine.press('ok');
  expect(engine.st.view).toBe('frame');
  engine.press('back');
  expect(engine.st.view).toBe('single');
  expect(engine.st.inGroup).toBeTruthy();

  // ▲ again expands strip into Burst Grid; DISP/BACK returns to strip, then exits burst
  engine.press('up');
  expect(engine.st.view).toBe('stack');
  engine.press('back');
  expect(engine.st.view).toBe('single');
  expect(engine.st.inGroup).toBeTruthy();
  engine.press('back');
  expect(engine.st.view).toBe('single');
  expect(engine.st.inGroup).toBeNull();
  expect(engine.st.disp).toBe(0);

  // REAR left ladder: inside burst -> Burst Grid -> Library
  engine.press('up');
  expect(engine.st.inGroup).toBeTruthy();
  engine.press('rl');
  expect(engine.st.view).toBe('stack');
  engine.press('rl');
  expect(engine.st.view).toBe('lib');
});

test('PlaybackEngine down toggles overlaid histogram on stills, up starts and down stops movies', () => {
  const engine = new PlaybackEngine(96);
  // Starts on normal still photo 100-0378
  expect(engine.st.photo?.type).toBe('still');
  expect(engine.st.histOverlay).toBe(false);
  expect(engine.currentHints().ud).toBe('▼ Histogram');

  // Down toggles overlaid histogram on, supports expanding to individual Y/R/G/B curves, down again toggles off
  engine.press('down');
  expect(engine.st.histOverlay).toBe(true);
  expect(engine.currentHints().ud).toBe('▼ Hide hist');
  const screen = document.createElement('div');
  engine.mount(screen);
  expect(screen.innerHTML).toContain('RGB HISTOGRAM');
  engine.setOption('histOverlayMode', 'channels');
  expect(screen.innerHTML).toContain('Y / R / G / B HISTOGRAM');
  expect(screen.innerHTML).toContain('hist-lanes');
  engine.unmount();
  engine.press('down');
  expect(engine.st.histOverlay).toBe(false);

  // Navigate to the movie clip
  const movie = engine.photos.find((p) => p.type === 'movie');
  expect(movie).toBeTruthy();
  engine.st.photo = movie ?? null;
  engine.st.movie.t = 10;
  expect(engine.st.movie.playing).toBe(false);
  expect(engine.currentHints().ud).toBe('▲ Play');

  // Up starts movie; Down stops movie and resets time to 0
  engine.press('up');
  expect(engine.st.movie.playing).toBe(true);
  expect(engine.currentHints().ud).toBe('▼ Stop');
  engine.press('down');
  expect(engine.st.movie.playing).toBe(false);
  expect(engine.st.movie.t).toBe(0);
  expect(engine.currentHints().ud).toBe('▲ Play');
});

test('PlaybackDemo mounts, drives controls, updates fixed hint slots, and disposes cleanly', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();
  await settled();

  try {
    expect(host.querySelector('h1')?.textContent).toBe('Fujimod Playback Demo');
    expect(host.querySelectorAll('.pb-hint .hs').length).toBe(12);
    expect(host.querySelector('.pb-screen')?.textContent).toContain('100-0378');

    // Open library with rear dial left button
    const rlButton = host.querySelector<HTMLButtonElement>('.camera-back button[data-key="rl"]');
    expect(rlButton).toBeTruthy();
    rlButton?.click();
    flush();
    expect(host.querySelector('.pb-screen .k-tabs')).toBeTruthy();
    expect(host.querySelector('.pb-hint [data-h="rd"] span')?.textContent).toBe('Grid size');

    // Switch layout to Filmstrip -> auto-hide switch disables
    const filmBtn = [...host.querySelectorAll<HTMLButtonElement>('.pb-opts button')].find(
      (b) => b.textContent === 'Filmstrip',
    );
    expect(filmBtn).toBeTruthy();
    filmBtn?.click();
    flush();
    const railHide = host.querySelector<HTMLInputElement>('#pb-rail-hide');
    expect(railHide?.disabled).toBe(true);
  } finally {
    dispose();
    host.remove();
  }
  expect(host.childNodes.length).toBe(0);
});

test('Q launches integrated Custom Settings Editor with real photo, themes, A|B compare, and clean exit', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();
  await settled();
  const press = (k: string) => {
    // AF-L has no key on the back; the legend reaches it
    const sel =
      k === 'afl' ? '.pb-hint button[data-h="afl"]' : `.camera-back button[data-key="${k}"]`;
    host.querySelector<HTMLButtonElement>(sel)?.click();
    flush();
  };

  try {
    // Press Q on single photo 100-0378 -> opens Custom Settings Editor in the BLACK theme
    press('q');
    const edHost = host.querySelector('.pb-editor-host');
    expect(edHost).toBeTruthy();
    expect(edHost?.className).toContain('k-theme-black');
    expect(edHost?.textContent).toContain('DSCF0378');
    // Q is now clean symmetric toggle back to Playback (with hold for Look Actions); AF-L owns A|B compare
    expect(host.querySelector('.pb-hint [data-h="q"] span')?.textContent).toBe('Playback / hold');
    expect(host.querySelector('.pb-hint [data-h="afl"] span')?.textContent).toBe('A|B compare');

    // Switch theme to Glass -> editor switches live to k-theme-glass
    const glassBtn = [...host.querySelectorAll<HTMLButtonElement>('.pb-opts button')].find(
      (b) => b.textContent === 'GLASS',
    );
    glassBtn?.click();
    flush();
    expect(host.querySelector('.pb-editor-host')?.className).toContain('k-theme-glass');

    // AF-L toggles A|B compare inside editor
    press('afl');
    expect(host.querySelector('.pb-hint [data-h="afl"] span')?.textContent).toBe('Exit A|B');
    expect(host.querySelector('.pb-hint [data-h="fd"] span')?.textContent).toBe('Swap B variant');
    press('afl');

    // AE-L peeks full-screen photo; BACK restores panel
    press('ael');
    expect(host.querySelector('.pb-hint [data-h="ael"] span')?.textContent).toBe('Show panel');
    press('back');
    expect(host.querySelector('.pb-hint [data-h="ael"] span')?.textContent).toBe('Peek photo');

    // Touch / wheel zoom & pan on editor preview surface + clickable reset badge
    const surface = host.querySelector<HTMLDivElement>('[data-preview-surface]');
    expect(surface).toBeTruthy();
    surface?.dispatchEvent(
      new WheelEvent('wheel', { deltaY: -220, clientX: 540, clientY: 240, bubbles: true }),
    );
    flush();
    const zoomReset = host.querySelector<HTMLButtonElement>('button[title="Reset zoom"]');
    expect(zoomReset).toBeTruthy();
    expect(zoomReset?.textContent).toContain('×');
    zoomReset?.click();
    flush();
    expect(host.querySelector('button[title="Reset zoom"]')).toBeNull();

    // CUSTOM SETTINGS lists the camera's custom settings C1 to C7
    press('up'); // FILM SIMULATION heading
    press('up'); // CUSTOM SETTINGS heading
    press('ok');
    const customText = host.querySelector('.pb-editor-host')?.textContent ?? '';
    for (const slot of ['C1', 'C2', 'C3', 'C4', 'C5', 'C6', 'C7'])
      expect(customText).toContain(slot);
    expect(customText).toContain('SAVE TO C…');
    expect(customText).toContain('COPY FROM FRAME…');
    press('ok');
    press('down');
    press('down');

    // Unedited: opens on ORIG; Q exits cleanly back to Playback
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('ORIG');
    press('q');
    expect(host.querySelector('.pb-editor-host')).toBeNull();
    expect(host.querySelector('.pb-screen')?.textContent).toContain('100-0378');

    // Re-open, dial film right (Classic Chrome -> Pro Neg Hi) -> auto-creates numbered look 1 PNH;
    // + NEW forks 2 PNH; D-pad inside LOOKS & RAW switches looks without touch; Q exits with zero nag
    press('q');
    press('right'); // dials to Pro Neg Hi -> auto-creates 1 PNH
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('1 PNH');
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('+ NEW');
    // Fork a second look from 1 PNH -> 2 PNH
    const newVerBtn = [...host.querySelectorAll<HTMLButtonElement>('.pb-ed-verbar button')].find(
      (b) => b.textContent?.includes('+ NEW'),
    );
    expect(newVerBtn).toBeTruthy();
    newVerBtn?.click();
    flush();
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('2 PNH');

    // Verify D-pad access to looks inside LOOKS & RAW (FRONT dial jumps to raw -> Look Choice strip)
    // Navigate up to LOOKS & RAW heading, expand, move to Look strip, step left back to 1 PNH, then right to 2 PNH
    press('up'); // FILM SIMULATION heading
    press('up'); // CUSTOM SETTINGS heading
    press('up'); // CROP heading
    press('up'); // LOOKS & RAW heading
    press('ok'); // expand LOOKS & RAW
    press('down'); // focus Look Choice strip
    expect(host.querySelector('.pb-hint [data-h="lr"] span')?.textContent).toBe('Switch variant');
    press('left'); // switch via D-pad from 2 PNH -> 1 PNH
    press('right'); // switch back to 2 PNH

    // Q exits immediately without any "UNSAVED EDITS" confirmation modal and creates EDIT · 2 stack (default Add to group mode)
    press('q');
    expect(host.querySelector('.pb-editor-host')).toBeNull();
    expect(host.querySelector('.pb-screen')?.textContent).toContain('EDIT · 2');
    expect(host.querySelector('.pb-screen')?.textContent).toContain('2 PNH');

    // Re-opening Q reloads the full saved looks (ORIG, 1 PNH, 2 PNH)
    press('q');
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('ORIG');
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('1 PNH');
    expect(host.querySelector('.pb-ed-verbar')?.textContent).toContain('2 PNH');
    press('q');

    // Step right to the 5-frame otter burst, pick 1 frame -> Q opens with ALL (5) & PICKED (1) batch controls
    press('right');
    press('up');
    press('ael');
    press('q');
    const burstEd = host.querySelector('.pb-editor-host');
    expect(burstEd?.textContent).toContain('ORIG');
    expect(burstEd?.textContent).toContain('ALL (5)');
    expect(burstEd?.textContent).toContain('PICKED (1)');
    // Editing auto-creates film-named look and Q exits cleanly without modal
    press('right');
    expect(burstEd?.textContent).toContain('1 PNH');
    press('q');
    expect(host.querySelector('.pb-editor-host')).toBeNull();

    // Switch to Promote to gallery mode -> editing a single still immediately stacks [ORIG, look] as EDIT · 2
    const promoteBtn = [...host.querySelectorAll<HTMLButtonElement>('.pb-opts button')].find(
      (b) => b.textContent === 'Promote to gallery',
    );
    expect(promoteBtn).toBeTruthy();
    promoteBtn?.click();
    flush();
    // Exit burst strip and step left to an unedited single photo
    press('back');
    press('left');
    press('left');
    press('q');
    press('right'); // auto-creates film-named look
    // Hold Q (Shift+Q on keyboard) -> opens VARIANT ACTIONS menu with NEW VARIANT, SAVE TO C3, REVERT TO ORIG
    document.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Q', shiftKey: true, bubbles: true }),
    );
    flush();
    expect(host.querySelector('.pb-editor-host')?.textContent).toContain('VARIANT ACTIONS');
    expect(host.querySelector('.pb-editor-host')?.textContent).toContain('NEW VARIANT (FORK)');
    expect(host.querySelector('.pb-editor-host')?.textContent).toContain('REVERT TO ORIG');
    press('back'); // close LOOK ACTIONS
    press('q'); // exits -> stacks [ORIG, look] into EDIT · 2 with the new look on top!
    expect(host.querySelector('.pb-screen')?.textContent).toContain('EDIT · 2');
  } finally {
    dispose();
    host.remove();
  }
});

test('Promote to gallery never orphans a standalone photo when forking a 2nd look on a promoted burst edit', () => {
  const engine = new PlaybackEngine(96);
  engine.setOption('groupEditMode', 'promote');
  // Step onto the 5-frame otter burst
  engine.press('right');
  const burst = engine.st.photo?.group;
  expect(burst?.kind).toBe('burst');
  const burstFrame = engine.st.photo!;
  const navBefore = engine.navList().length;
  const burstCountBefore = burst!.frames.length;

  // 1st edit on burst frame -> promotes 1 standalone photo beside untouched burst (+1 nav item)
  const v0 = {
    id: 'as-shot',
    label: 'ORIG',
    filmId: 'classic-chrome',
    film: {} as never,
    recipeName: 'KODACHROME 64',
    slot: 'C3',
    recipe: { shiftR: 0, shiftB: 0 },
    filmOnly: false,
  };
  const v1 = { ...v0, id: 'edit-1', label: '1 PNH', filmId: 'pro-neg-hi' };
  const promoted1 = engine.applyPhotoVersion(burstFrame, {
    versions: [v0, v1],
    activeVersion: 1,
    recipeName: 'Kodachrome 64',
    film: 'CLASSIC CHROME',
    slot: 'C3',
    summary: {},
  });
  expect(promoted1).toBeTruthy();
  expect(promoted1?.group).toBeNull();
  expect(burst!.frames.length).toBe(burstCountBefore);
  expect(engine.navList().length).toBe(navBefore + 1);

  // 2nd look forked from the promoted photo -> upgrades promoted1 into EDIT · 2 stack (still +1 nav item, ZERO orphans, burst untouched!)
  const v2 = { ...v0, id: 'edit-2', label: '2 ACROS', filmId: 'acros' };
  const promoted2 = engine.applyPhotoVersion(promoted1, {
    versions: [v0, v1, v2],
    activeVersion: 2,
    recipeName: 'Tri-X 400',
    film: 'ACROS',
    slot: 'C1',
    summary: {},
  });
  expect(promoted2?.group?.kind).toBe('edit');
  expect(promoted2?.group?.frames.length).toBe(2);
  expect(promoted1?.group).toBe(promoted2?.group);
  expect(burst!.frames.length).toBe(burstCountBefore);
  expect(engine.navList().length).toBe(navBefore + 1);
});

test('Add to group (ingroup) mode creates EDIT stack on standalone still, appends inside burst, and supports GO TO ORIGINAL', () => {
  const engine = new PlaybackEngine(96);
  engine.setOption('groupEditMode', 'ingroup');
  const v0 = {
    id: 'as-shot',
    label: 'ORIG',
    filmId: 'classic-chrome',
    film: {} as never,
    recipeName: 'KODACHROME 64',
    slot: 'C3',
    recipe: { shiftR: 0, shiftB: 0 },
    filmOnly: false,
  };
  const v1 = { ...v0, id: 'edit-1', label: '1 PNH', filmId: 'pro-neg-hi' };
  const v2 = { ...v0, id: 'edit-2', label: '2 ACROS', filmId: 'acros' };

  // 1) Standalone still -> creates 2-frame EDIT group with latest look picked & set as key
  const standalone = engine.st.photo!;
  expect(standalone.group).toBeNull();
  const navBeforeStandalone = engine.navList().length;
  const sEdit1 = engine.applyPhotoVersion(standalone, {
    versions: [v0, v1],
    activeVersion: 1,
    recipeName: 'Kodachrome 64',
    film: 'CLASSIC CHROME',
    slot: 'C3',
    summary: {},
  });
  expect(sEdit1?.group?.kind).toBe('edit');
  expect(sEdit1?.group?.frames.length).toBe(2);
  expect(sEdit1?.picked).toBe(true);
  expect(sEdit1?.group?.key).toBe(sEdit1);
  expect(engine.navList().length).toBe(navBeforeStandalone);

  // Fork 2nd look on that EDIT group -> 3 frames, latest look becomes key
  const sEdit2 = engine.applyPhotoVersion(sEdit1, {
    versions: [v0, v1, v2],
    activeVersion: 2,
    recipeName: 'Tri-X 400',
    film: 'ACROS',
    slot: 'C1',
    summary: {},
  });
  expect(sEdit2?.group).toBe(sEdit1?.group);
  expect(sEdit2?.group?.frames.length).toBe(3);
  expect(sEdit2?.group?.key).toBe(sEdit2);

  // 2) Already-grouped burst -> adds edited version directly into that same burst (N -> N+1 -> N+2)
  engine.press('right');
  const burst = engine.st.photo?.group;
  expect(burst?.kind).toBe('burst');
  const burstFrame = engine.st.photo!;
  const burstCountBefore = burst!.frames.length;
  const navBeforeBurst = engine.navList().length;

  const bEdit1 = engine.applyPhotoVersion(burstFrame, {
    versions: [v0, v1],
    activeVersion: 1,
    recipeName: 'Kodachrome 64',
    film: 'CLASSIC CHROME',
    slot: 'C3',
    summary: {},
  });
  expect(bEdit1?.group).toBe(burst);
  expect(burst!.frames.length).toBe(burstCountBefore + 1);
  expect(bEdit1?.picked).toBe(true);
  expect(burst!.key).toBe(bEdit1);
  expect(engine.navList().length).toBe(navBeforeBurst);

  // Fork 2nd look -> adds into same burst (N+2); re-editing same look updates in place (stays N+2)
  const bEdit2 = engine.applyPhotoVersion(bEdit1, {
    versions: [v0, v1, v2],
    activeVersion: 2,
    recipeName: 'Tri-X 400',
    film: 'ACROS',
    slot: 'C1',
    summary: {},
  });
  expect(bEdit2?.group).toBe(burst);
  expect(burst!.frames.length).toBe(burstCountBefore + 2);
  expect(burst!.key).toBe(bEdit2);

  engine.applyPhotoVersion(bEdit2, {
    versions: [v0, v1, v2],
    activeVersion: 2,
    recipeName: 'Tri-X 400',
    film: 'ACROS',
    slot: 'C1',
    summary: {},
  });
  expect(burst!.frames.length).toBe(burstCountBefore + 2);

  // 3) MENU/OK then Fn on the edited burst cover exposes GO TO ORIGINAL and jumps straight to burstFrame
  engine.press('ok');
  expect(engine.st.view).toBe('frame');
  engine.press('fn');
  expect(engine.st.view).toBe('actions');
  // Navigate down to GO TO ORIGINAL (RATING=0, PROTECT=1, RAW CONVERSION=2, GO TO ORIGINAL=3)
  engine.press('down');
  engine.press('down');
  engine.press('down');
  engine.press('ok');
  expect(engine.st.view).toBe('single');
  expect(engine.st.photo).toBe(burstFrame);
  expect(engine.st.inGroup).toBe(burst);
});

test('Erasing an edited copy prunes its look without touching RAW; erasing original JPEG+RAW keeps edits as plain JPEGs', () => {
  let editorOpened = false;
  const engine = new PlaybackEngine(96, undefined, {
    onOpenEditor: () => {
      editorOpened = true;
    },
  });
  expect(engine.OPT.groupEditMode).toBe('ingroup');
  const orig = engine.st.photo!;
  expect(orig.raw).toBe(true);
  expect(orig.jpeg).toBe(true);

  const v0 = {
    id: 'as-shot',
    label: 'ORIG',
    filmId: 'classic-chrome',
    film: {} as never,
    recipeName: 'KODACHROME 64',
    slot: 'C3',
    recipe: { shiftR: 0, shiftB: 0 },
    filmOnly: false,
  };
  const v1 = { ...v0, id: 'edit-1', label: '1 CC', filmId: 'classic-chrome' };
  const v2 = { ...v0, id: 'edit-2', label: '2 ACROS', filmId: 'acros' };

  const edit1 = engine.applyPhotoVersion(orig, {
    versions: [v0, v1],
    activeVersion: 1,
    dataUrl: 'data:image/jpeg;base64,edit1',
    recipeName: 'Kodachrome 64',
    film: 'CLASSIC CHROME',
    slot: 'C3',
    summary: {},
  });
  const edit2 = engine.applyPhotoVersion(edit1, {
    versions: [v0, v1, v2],
    activeVersion: 2,
    dataUrl: 'data:image/jpeg;base64,edit2',
    recipeName: 'Tri-X 400',
    film: 'ACROS',
    slot: 'C1',
    summary: {},
  });
  expect(edit1?.raw).toBe(false);
  expect(edit2?.raw).toBe(false);
  expect(orig.versions?.length).toBe(3);

  // 1) Erasing edit1 deletes only its JPEG and prunes edit-1 from orig & edit2 without touching orig.raw
  // (Erase dialog defaults focus to CANCEL at bottom; step up to row 0 = ERASE THIS FRAME)
  engine.st.inGroup = orig.group;
  engine.st.photo = edit1;
  engine.press('eraseLong');
  expect(engine.st.view).toBe('erase');
  for (let i = 0; i < 5; i++) engine.press('up');
  engine.press('ok'); // ERASE THIS FRAME
  expect(edit1?.erased).toBe(true);
  expect(orig.erased).toBe(false);
  expect(orig.raw).toBe(true);
  expect(orig.versions?.map((v) => v.id)).toEqual(['as-shot', 'edit-2']);
  expect(edit2?.versions?.map((v) => v.id)).toEqual(['as-shot', 'edit-2']);
  expect(edit2?.activeVersion).toBe(1);

  // 2) ERASE JPEG ONLY on orig keeps RAW so edit2 remains linked and editable
  engine.st.photo = orig;
  engine.press('eraseLong');
  for (let i = 0; i < 6; i++) engine.press('up');
  engine.press('down'); // row 1 = ERASE JPEG ONLY
  engine.press('ok');
  expect(orig.erased).toBe(false);
  expect(orig.jpeg).toBe(false);
  expect(orig.raw).toBe(true);
  expect(edit2?.sourcePhotoNo).toBe(orig.no);

  // 3) Erasing orig (RAW) detaches surviving edit2 into a standalone rendered JPEG (no RAW link)
  engine.st.photo = orig;
  engine.press('eraseLong');
  for (let i = 0; i < 6; i++) engine.press('up');
  engine.press('ok'); // row 0 = ERASE THIS FRAME (RAW)
  expect(orig.erased).toBe(true);
  expect(edit2?.erased).toBe(false);
  expect(edit2?.jpeg).toBe(true);
  expect(edit2?.raw).toBe(false);
  expect(edit2?.developedUrl).toBe('data:image/jpeg;base64,edit2');
  expect(edit2?.versionLabel).toBe('2 ACROS');
  expect(edit2?.sourcePhotoNo).toBeUndefined();
  expect(edit2?.versions).toBeUndefined();

  // Pressing Q on the surviving JPEG-only edit does not open RAW editor
  engine.st.photo = edit2!;
  engine.press('q');
  expect(editorOpened).toBe(false);
});

test('Clickable hint bar and guided tour drive controls, pulse buttons, and track progress', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();
  await settled();

  try {
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('0/10');
    expect(host.querySelector('.pb-tour-bar')).toBeTruthy();
    // Opening on single photo 100-0378: step 1 highlights ▶ to reach the otter burst
    expect(host.querySelectorAll('.camera-back .tour-target').length).toBe(1);
    expect(host.querySelector('.camera-back button[data-key="right"]')?.className).toContain(
      'tour-target',
    );

    // Step right via hint bar onto the otter burst -> highlight shifts to ▲
    const lrHint = host.querySelector<HTMLButtonElement>('.pb-hint button[data-h="lr"]');
    lrHint?.click();
    flush();
    expect(host.querySelector('.camera-back button[data-key="up"]')?.className).toContain(
      'tour-target',
    );

    // Clicking ▲ ▼ hint opens the burst strip, pulses the up button, updates prompt, and checks off step 1
    const udHint = host.querySelector<HTMLButtonElement>('.pb-hint button[data-h="ud"]');
    expect(udHint?.disabled).toBe(false);
    udHint?.click();
    flush();
    expect(host.querySelector('.pb-screen .strip')?.textContent).toContain('AF-L COMPARE');
    expect(host.querySelector('.camera-back button[data-key="up"]')?.className).toContain(
      'is-pulsed',
    );
    expect(host.querySelector('.pb-tour-prompt')?.textContent).toContain('Strip open');
    expect(host.querySelector('.camera-back button[data-key="right"]')?.className).toContain(
      'tour-target',
    );
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('1/10');

    // Clicking AF-L hint opens Compare and advances tour progress to 2/10
    const aflHint = host.querySelector<HTMLButtonElement>('.pb-hint button[data-h="afl"]');
    aflHint?.click();
    flush();
    expect(host.querySelector('.pb-screen')?.textContent).toContain('COMPARE');
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('2/10');
    expect(host.querySelector('.pb-tour-title')?.textContent).toBe('Side-by-side compare');

    // First soft-reject shows one-time contextual toast
    const eraseBtn = host.querySelector<HTMLButtonElement>('.camera-back button[data-key="erase"]');
    eraseBtn?.click();
    flush();
    expect(host.querySelector('.pb-screen .toast')?.textContent).toContain('SOFT-REJECTED');
    expect(host.querySelector('.pb-tour-toggle')?.textContent).toContain('3/10');
    expect(host.querySelector('.pb-tour-title')?.textContent).toBe('Safe soft-rejects');

    // Dismissing the tour collapses the bar while keeping header toggle
    const closeBtn = host.querySelector<HTMLButtonElement>(
      'button[aria-label="Close guided tour"]',
    );
    closeBtn?.click();
    flush();
    expect(host.querySelector('.pb-tour-bar')).toBeNull();
    expect(host.querySelector('.pb-tour-toggle')?.getAttribute('aria-expanded')).toBe('false');
  } finally {
    dispose();
    host.remove();
  }
});

test('Guided tour moves on to the next unfinished step after leaving a finished one', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();
  await settled();
  const press = (k: string) => {
    host.querySelector<HTMLButtonElement>(`.camera-back button[data-key="${k}"]`)?.click();
    flush();
  };
  const title = () => host.querySelector('.pb-tour-title')?.textContent;

  try {
    expect(title()).toBe('Grouped bursts');
    press('right');
    press('up');
    // Step 1 is done; the bar stays while the strip is open
    expect(title()).toBe('Grouped bursts');
    expect(host.querySelector('.pb-tour-prompt')?.textContent).toContain('Strip open');
    press('down');
    // Closing the strip leaves step 1, so the bar shows step 2 and its target
    expect(title()).toBe('Side-by-side compare');
    // AF-L has no key on the back; the legend and keyboard reach it
    expect(host.querySelector('.camera-back .tour-target')).toBeNull();
    // Entering the Library out of order shows that step, not the stale step 2 prompt
    press('rl');
    expect(title()).toBe('Library & Calendar');
    expect(host.querySelector('.camera-back button[data-key="up"]')?.className).not.toContain(
      'tour-target',
    );
  } finally {
    dispose();
    host.remove();
  }
});

test('MENU/OK raises THIS FRAME: tools, rating stars, lowering and the front dial', () => {
  const engine = new PlaybackEngine(96);
  const photo = engine.st.photo!;
  expect(photo.type).not.toBe('movie');
  const picked = photo.picked;
  const rating = photo.rating;

  engine.press('ok');
  expect(engine.st.view).toBe('frame');
  expect(engine.st.frame.from).toBe('single');
  expect(engine.st.photo).toBe(photo);

  // PICK is the first tool; OK uses it
  expect(engine.st.frame.focus).toBe(0);
  engine.press('ok');
  expect(photo.picked).toBe(!picked);
  expect(engine.st.view).toBe('frame');

  // ◀▶ move along the tools and stop at the ends
  engine.press('left');
  expect(engine.st.frame.focus).toBe(0);
  engine.press('right');
  expect(engine.st.frame.focus).toBe(1);

  // OK on RATING opens the stars; ◀▶ and ▲▼ set them; OK puts them away
  engine.press('ok');
  expect(engine.st.frame.stars).toBe(true);
  engine.press('right');
  engine.press('up');
  expect(photo.rating).toBe(Math.min(5, rating + 2));
  engine.press('left');
  engine.press('down');
  engine.press('down');
  expect(photo.rating).toBe(Math.max(0, Math.min(5, rating + 2) - 3));
  engine.press('ok');
  expect(engine.st.frame.stars).toBe(false);
  expect(engine.st.view).toBe('frame');

  // The front dial steps to the next shot with the drawer staying up
  engine.press('fr');
  expect(engine.st.view).toBe('frame');
  expect(engine.st.photo).not.toBe(photo);

  // ▲ lowers the drawer back to the screen it came from
  engine.press('up');
  expect(engine.st.view).toBe('single');
});

test('THIS FRAME is raised by OK in the burst grid and by OK or Q on a movie', () => {
  const engine = new PlaybackEngine(96);
  const movie = engine.photos.find((p) => p.type === 'movie' && !p.erased)!;
  engine.st.photo = movie;
  engine.press('q');
  expect(engine.st.view).toBe('frame');
  engine.press('back');
  expect(engine.st.view).toBe('single');

  // OK pauses a playing movie and raises THIS CLIP otherwise
  engine.press('up');
  expect(engine.st.movie.playing).toBe(true);
  engine.press('ok');
  expect(engine.st.movie.playing).toBe(false);
  expect(engine.st.view).toBe('single');
  engine.press('ok');
  expect(engine.st.view).toBe('frame');
  engine.press('back');

  // OK in a burst's grid raises the drawer for the focused frame
  const burst = engine.photos.find((p) => p.group && !p.erased)!;
  engine.st.photo = burst;
  engine.press('up');
  engine.press('up');
  expect(engine.st.view).toBe('stack');
  engine.press('ok');
  expect(engine.st.view).toBe('frame');
  expect(engine.st.frame.from).toBe('stack');
  engine.press('up');
  expect(engine.st.view).toBe('stack');
});

test('the screen carries the kit theme of the Display switch, BLACK first', async () => {
  const host = document.createElement('div');
  document.body.append(host);
  const dispose = render(() => <PlaybackDemo />, host);
  flush();
  await settled();
  try {
    const screen = () => host.querySelector<HTMLElement>('.pb-screen');
    expect(screen()?.className).toContain('k-theme-black');
    expect(screen()?.className).toContain('k-square');
    expect(screen()?.getAttribute('style')).toContain('--k-ink:');

    const labels = [...host.querySelectorAll<HTMLButtonElement>('.pb-opts .seg button')]
      .map((b) => b.textContent)
      .filter((t) => THEME_ORDER.some((id) => THEMES[id].name === t));
    expect(labels).toEqual(THEME_ORDER.map((id) => THEMES[id].name));

    const glass = [...host.querySelectorAll<HTMLButtonElement>('.pb-opts button')].find(
      (b) => b.textContent === 'GLASS',
    );
    glass?.click();
    flush();
    expect(screen()?.className).toContain('k-theme-glass');
    expect(screen()?.className).not.toContain('k-square');
    expect(screen()?.getAttribute('style')).toContain('--k-blur: blur(22px)');
  } finally {
    dispose();
    host.remove();
  }
});
