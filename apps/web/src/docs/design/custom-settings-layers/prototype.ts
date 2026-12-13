/** One independent simulation per mounted design page. */
export function mountLayers(root: ShadowRoot) {
  const main = document.createElement('main');
  const sheet = document.createElement('dialog');
  root.append(main, sheet);
  const colors = ['#bb96ff', '#64e2c3', '#ffc071', '#ff90b6', '#87bcff', '#d3e97a'];
  const labels = [
    'FILM SIMULATION',
    'WHITE BALANCE',
    'HIGHLIGHT TONE',
    'SHADOW TONE',
    'COLOR',
    'SHARPNESS',
    'NOISE REDUCTION',
    'DYNAMIC RANGE',
    'GRAIN EFFECT',
    'COLOR CHROME',
    'CLARITY',
    'ISO',
    'IMAGE QUALITY',
    'IMAGE SIZE',
    'FOCUS MODE',
    'SELF-TIMER',
  ];
  const range = ['−2', '−1', '0', '+1', '+2', '+3', '+4'];
  const options = [
    ['Classic Chrome', 'Provia', 'Velvia', 'Astia', 'Acros'],
    ['Auto', 'Daylight', 'Shade', '4800 K', '5600 K'],
    range,
    range,
    range,
    range,
    range,
    ['100%', '200%', '400%'],
    ['Off', 'Weak', 'Strong'],
    ['Off', 'Weak', 'Strong'],
    range,
    ['Auto', '200', '400', '800'],
    ['Fine', 'Normal', 'RAW'],
    ['L 3:2', 'M 3:2', 'S 3:2'],
    ['AF-S', 'AF-C', 'MF'],
    ['Off', '2 sec', '10 sec'],
  ];
  type Recipe = {
    draft: Map<number, number>;
    name: string;
    values: number[];
    included: Set<number>;
  };
  type Layer = {
    id: number;
    name?: string;
    links: Record<number, number>;
    slots: Recipe[];
    active: number;
    tile: boolean;
  };
  const defaults: number[] = options.map((o) => (o === range ? 2 : 0));
  const manual = [...defaults];
  function recipe(name: string, changes: Record<number, number>): Recipe {
    const values = [...defaults];
    for (const [i, v] of Object.entries(changes)) values[+i] = v;
    return { draft: new Map(), name, values, included: new Set(Object.keys(changes).map(Number)) };
  }
  const base = ['Chrome', 'Provia', 'Velvia', 'Soft light', 'Mono', 'Cinema', 'Portrait'].map(
    (name, i) => recipe(name, { 0: i % 5, 1: 0, 2: 1, 3: 3, 4: i ? 3 : 1, 5: 2, 6: 0, 7: 1 }),
  );
  const light = [
    recipe('Golden hour', { 1: 4, 2: 0, 4: 3 }),
    recipe('Overcast', { 1: 2, 3: 1 }),
    recipe('Neon', { 1: 3, 4: 6 }),
  ];
  const finish = [
    recipe('Punch', { 3: 4, 4: 4 }),
    recipe('Muted', { 4: 0, 5: 1 }),
    recipe('Grain', { 8: 2 }),
  ];
  const library = [
    recipe('Soft fade', { 2: 0, 3: 1, 4: 1, 8: 1 }),
    recipe('Blue hour', { 1: 3, 4: 3 }),
    ...base,
    ...light,
    ...finish,
  ];
  const fresh = location.search.includes('base');
  const layers: Layer[] = (fresh ? [base] : [base, light, finish]).map((slots, id) => ({
    id,
    links: {},
    slots,
    active: 0,
    tile: true,
  }));
  function escapeName(name: string) {
    return name
      .replaceAll('&', '&amp;')
      .replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;')
      .replaceAll('"', '&quot;');
  }
  const layerName = (l: number) => escapeName(layers[l].name?.trim() || 'Layer ' + (l + 1));
  let tab = location.hash.startsWith('#controls') ? 3 : 0;
  const tint = (l: number) =>
    l < 0 ? '#dedfe3' : (colors[l] ?? 'hsl(' + ((l * 137) % 360) + ' 75% 75%)');
  const color = (l: number) => tint(layers[l]?.id ?? l);
  const style = (l: number) => 'style="--c:' + color(l) + '"';
  const code = (l: number, s = layers[l].active) => (s < 0 ? 'OFF' : 'C' + (10 * l + s + 1));
  const active = (l: number) => layers[l].slots[layers[l].active];
  const owners = (i: number) => layers.map((_, l) => l).filter((l) => active(l)?.included.has(i));
  let autoSave = false;
  const current = (i: number, l = owners(i).at(-1)) =>
    l === undefined ? manual[i] : (active(l).draft.get(i) ?? active(l).values[i]);
  const value = (i: number, l = owners(i).at(-1)) => options[i][current(i, l)];
  const marker = '<i class="unsaved" aria-label="Unsaved edit"></i>';
  const slotDot = (l: number, s = layers[l].active) =>
    layers[l].slots[s]?.draft.size ? marker : '';
  const dot = (i: number, l = owners(i).at(-1)) =>
    l !== undefined && active(l).draft.has(i) ? marker : '';
  function save(r: Recipe, i: number, j: number) {
    r.values[i] = j;
    r.draft.delete(i);
    r.included.add(i);
  }
  const badge = (l: number, s?: number) =>
    '<span class="code" ' + style(l) + '>' + code(l, s) + '</span>';
  const title = (a: string, b = '') => '<div class="title">' + a + '<span>' + b + '</span></div>';
  const check = (yes: boolean) =>
    '<span class="check ' + (yes ? 'on' : '') + '">' + (yes ? '✓' : '') + '</span>';
  const icon =
    '<svg viewBox="0 0 28 28" fill="none" stroke-width="2.3" stroke-linejoin="round" stroke-linecap="round"><path stroke="#bb96ff" d="M3 19l11 6 11-6"/><path stroke="#64e2c3" d="M3 14l11 6 11-6"/><path stroke="#ffc071" d="M3 9l11-6 11 6-11 6z"/></svg>';
  function bind(root: Element, key: string, fn: (n: number) => void) {
    root
      .querySelectorAll<HTMLButtonElement>('[data-' + key + ']')
      .forEach((b) => (b.onclick = () => fn(Number(b.dataset[key]))));
  }
  function show(name: string, body: string, back?: () => void) {
    const pos = sheet.open && sheet.querySelector('h2')?.textContent === name ? sheet.scrollTop : 0;
    sheet.innerHTML =
      '<header>' +
      (back ? '<button data-back>‹ Back</button>' : '') +
      '<h2>' +
      name +
      '</h2><button data-close>Done</button></header>' +
      body;
    bind(sheet, 'close', () => sheet.close());
    if (back) bind(sheet, 'back', back);
    if (!sheet.open) sheet.showModal();
    sheet.scrollTop = pos;
  }
  sheet.onclick = (e) => {
    if (!sheet.oncancel && e.target === sheet && e.clientY < sheet.getBoundingClientRect().top)
      sheet.close();
  };
  function step(l: number, d: number) {
    const a = layers[l],
      n = a.slots.length + 1;
    a.active = ((a.active + 1 + d + n) % n) - 1;
    render();
  }
  function tile(l: number) {
    return (
      '<div class="tile" data-swipe="' +
      l +
      '" ' +
      style(l) +
      '><small>' +
      layerName(l) +
      '</small><div class="steps"><button aria-label="Previous layer ' +
      (l + 1) +
      ' slot" data-prev="' +
      l +
      '">‹</button><b>' +
      code(l) +
      slotDot(l) +
      '</b><button aria-label="Next layer ' +
      (l + 1) +
      ' slot" data-next="' +
      l +
      '">›</button></div><button data-layer="' +
      l +
      '">' +
      (active(l)?.name ?? 'Select') +
      '</button></div>'
    );
  }
  function row(i: number) {
    const stack = owners(i),
      l = stack.at(-1);
    return (
      '<button data-row="' +
      i +
      '" class="row" ' +
      (l === undefined ? '' : style(l)) +
      '><span class="rail">' +
      stack.map((k) => '<i ' + style(k) + '></i>').join('') +
      '</span><span class="grow">' +
      labels[i] +
      '</span><strong>' +
      dot(i) +
      value(i) +
      '</strong>' +
      (l === undefined ? '' : badge(l)) +
      '</button>'
    );
  }
  function quick() {
    const tiles = layers.flatMap((a, l) => (a.tile ? [l] : []));
    const short = [
      'FILM',
      'WB',
      'H TONE',
      'S TONE',
      'COLOR',
      'SHARP',
      'NR',
      'DR',
      'GRAIN',
      'CHROME',
      'CLARITY',
      'ISO',
      'QUALITY',
      'SIZE',
      'FOCUS',
      'TIMER',
    ];
    return (
      title('Q menu', '<button data-config>Edit tiles</button>') +
      '<div class="grid">' +
      tiles
        .map(
          (l) =>
            '<button class="panel" data-quick="' +
            l +
            '" data-swipe="' +
            l +
            '" ' +
            style(l) +
            '><small>' +
            layerName(l) +
            '</small><strong>‹ ' +
            code(l) +
            slotDot(l) +
            ' ›</strong></button>',
        )
        .join('') +
      short
        .slice(0, 16 - tiles.length)
        .map(
          (s, i) =>
            '<button class="panel" data-row="' +
            i +
            '" ' +
            style(owners(i).at(-1) ?? -1) +
            '><small>' +
            s +
            '</small><strong>' +
            dot(i) +
            value(i).replace('Classic Chrome', 'CC') +
            '</strong></button>',
        )
        .join('') +
      '</div>' +
      title('Image quality') +
      row(4) +
      row(3) +
      row(1)
    );
  }
  function configure() {
    show(
      'Q tiles',
      layers
        .map(
          (a, l) =>
            '<button class="entry" data-toggle="' +
            l +
            '" ' +
            style(l) +
            '>' +
            check(a.tile) +
            layerName(l) +
            ' ' +
            badge(l) +
            '</button>',
        )
        .join(''),
    );
    bind(sheet, 'toggle', (l) => {
      layers[l].tile = !layers[l].tile;
      render();
      configure();
    });
  }
  function render() {
    if (tab === 3 && picker !== null) {
      controlPicker(picker);
      return;
    }
    main.innerHTML =
      '<header>' +
      icon +
      '<h1>Custom settings</h1><button class="dim" data-reset>Reset</button><button data-order>' +
      (tab === 3 && editingControls ? 'Done' : 'Edit') +
      '</button></header><nav>' +
      ['Settings', 'Q menu', 'Library', 'Controls']
        .map(
          (t, i) =>
            '<button class="' +
            (i === tab ? 'selected' : '') +
            '" data-tab="' +
            i +
            '">' +
            t +
            '</button>',
        )
        .join('') +
      '</nav>' +
      (tab === 0
        ? '<section>' +
          layers.map((_, l) => tile(l)).join('') +
          '</section>' +
          title(
            'Image quality',
            '<button class="auto" data-auto aria-pressed="' +
              autoSave +
              '">Auto Save ' +
              (autoSave ? 'On' : 'Off') +
              '</button>',
          ) +
          labels
            .slice(0, 11)
            .map((_, i) => row(i))
            .join('') +
          title('Shooting') +
          labels
            .slice(11)
            .map((_, i) => row(i + 11))
            .join('')
        : tab === 1
          ? quick()
          : tab === 3
            ? controls()
            : title('Recipes', '<button data-favorites>Favorites</button>') +
              library
                .map(
                  (r, i) =>
                    '<button class="entry" data-recipe="' +
                    i +
                    '"><span class="grow">' +
                    r.name +
                    '</span>' +
                    layers
                      .map((a, l) =>
                        a.slots
                          .map((s, j) => (s === r ? badge(l, j) + slotDot(l, j) : ''))
                          .join(''),
                      )
                      .join('') +
                    '<span class="dim">›</span></button>',
                )
                .join(''));
    bind(main, 'tab', (t) => {
      editingControls = false;
      removing = -1;
      tab = t;
      render();
      window.scrollTo(0, 0);
    });
    bind(main, 'auto', () => {
      if (!autoSave && library.some((r) => r.draft.size)) {
        show(
          'Save pending edits?',
          '<button class="primary" data-accept>Save all and enable Auto Save</button>',
        );
        sheet.querySelector('[data-close]')!.textContent = 'Cancel';
        bind(sheet, 'accept', () => {
          library.forEach((r) => r.draft.forEach((v, i) => save(r, i, v)));
          autoSave = true;
          sheet.close();
          render();
        });
      } else {
        autoSave = !autoSave;
        render();
      }
    });
    bind(main, 'order', () => {
      if (tab !== 3) return startOrder();
      editingControls = !editingControls;
      removing = -1;
      render();
    });
    if (tab === 3) bindControls();
    bind(main, 'reset', () => {
      history.replaceState(null, '', location.pathname + location.search);
      location.reload();
    });
    bind(main, 'prev', (l) => step(l, -1));
    bind(main, 'next', (l) => step(l, 1));
    main.querySelectorAll<HTMLButtonElement>('[data-quick]').forEach(
      (b) =>
        (b.onclick = (e) => {
          const l = Number(b.dataset.quick),
            box = b.getBoundingClientRect(),
            x = (e.clientX - box.left) / box.width;
          if (!e.detail || (x > 0.3 && x < 0.7)) choose(l);
          else step(l, x < 0.3 ? -1 : 1);
        }),
    );
    bind(main, 'layer', choose);
    bind(main, 'config', configure);
    bind(main, 'recipe', (i) => detail(library[i]));
    bind(main, 'favorites', () => favorites());
    main.querySelectorAll<HTMLElement>('[data-swipe]').forEach((b) => {
      let x = 0;
      b.onpointerdown = (e) => {
        x = e.clientX;
        if (e.target instanceof Element) e.target.setPointerCapture(e.pointerId);
      };
      b.onpointerup = (e) => {
        if (Math.abs(x - e.clientX) > 24) {
          e.preventDefault();
          step(Number(b.dataset.swipe), Math.sign(x - e.clientX));
        }
      };
    });
    main.querySelectorAll<HTMLButtonElement>('[data-row]').forEach((b) => {
      const i = Number(b.dataset.row);
      let timer = 0,
        held = false;
      b.onpointerdown = () => {
        held = false;
        timer = window.setTimeout(() => {
          held = true;
          include(i);
        }, 450);
      };
      b.onpointerup = b.onpointercancel = b.onpointerleave = () => clearTimeout(timer);
      b.oncontextmenu = (e) => {
        e.preventDefault();
        clearTimeout(timer);
        held = true;
        include(i);
      };
      b.onclick = () => {
        if (!held) pick(i);
        held = false;
      };
    });
  }
  function choose(l: number) {
    const a = layers[l];
    show(
      layerName(l),
      [...a.slots, undefined]
        .map(
          (r, j) =>
            '<button class="entry" data-slot="' +
            (r ? j : -1) +
            '" ' +
            style(l) +
            '>' +
            badge(l, r ? j : -1) +
            slotDot(l, r ? j : -1) +
            '<span class="grow">' +
            (r?.name ?? 'Off') +
            '</span>' +
            (a.active === (r ? j : -1) ? '✓' : '') +
            '</button>',
        )
        .join(''),
    );
    bind(sheet, 'slot', (j) => {
      a.active = j;
      render();
      sheet.close();
    });
  }
  function include(i: number) {
    const winner = owners(i).at(-1),
      v = current(i);
    const entries = layers
      .map((_, l) => {
        const r = active(l);
        if (!r) return '';
        const included = r.included.has(i);
        const action = !included ? 'ADD TO ' : autoSave ? 'INCLUDED IN ' : 'SAVE TO ';
        const before = included && !autoSave && current(i, l) !== v ? value(i, l) + ' → ' : '';
        return (
          '<div class="entry save" ' +
          style(l) +
          '><button data-include="' +
          l +
          '" aria-label="' +
          (included ? 'Remove from ' : 'Add to ') +
          code(l) +
          '">' +
          check(included) +
          '</button><button class="grow line" data-save="' +
          l +
          '" ' +
          (included && autoSave ? 'disabled' : '') +
          '><span class="grow">' +
          action +
          badge(l) +
          '</span><strong>' +
          dot(i, l) +
          before +
          (autoSave && included ? value(i, l) : value(i)) +
          '</strong>' +
          (winner === l ? '<span class="dim">Wins</span>' : '') +
          '</button></div>'
        );
      })
      .reverse()
      .join('');
    const revert =
      winner !== undefined && active(winner).draft.has(i)
        ? '<button class="flat" data-revert>Revert to ' +
          options[i][active(winner).values[i]] +
          '</button>'
        : '';
    show(labels[i] + '  ' + value(i), entries + revert || '<p>All layers off</p>');
    bind(sheet, 'save', (l) => {
      save(active(l), i, v);
      render();
      sheet.close();
    });
    bind(sheet, 'revert', () => {
      if (winner !== undefined) active(winner).draft.delete(i);
      render();
      sheet.close();
    });
    bind(sheet, 'include', (l) => {
      const r = active(l);
      if (r.included.delete(i)) r.draft.delete(i);
      else save(r, i, v);
      render();
      include(i);
    });
  }
  function pick(i: number, r?: Recipe) {
    const l = owners(i).at(-1);
    const selected = r ? r.values[i] : current(i);
    show(
      labels[i],
      (!r
        ? '<button class="flat" data-stack>Custom settings ' +
          owners(i)
            .map((k) => badge(k))
            .join('') +
          '</button>'
        : '') +
        options[i]
          .map(
            (o, j) =>
              '<button class="entry" data-option="' +
              j +
              '">' +
              o +
              (selected === j ? ' ✓' : '') +
              '</button>',
          )
          .join(''),
      r ? () => edit(r) : undefined,
    );
    bind(sheet, 'stack', () => include(i));
    bind(sheet, 'option', (j) => {
      if (r) save(r, i, j);
      else if (l === undefined) manual[i] = j;
      else if (autoSave || active(l).values[i] === j) save(active(l), i, j);
      else active(l).draft.set(i, j);
      render();
      if (r) edit(r);
      else sheet.close();
    });
  }
  function detail(r: Recipe) {
    show(
      r.name,
      '<button class="primary" data-add>ADD TO FAVORITES</button><button class="flat" data-edit>Edit settings</button>' +
        title('Included settings', String(r.included.size)) +
        labels
          .map((name, i) =>
            r.included.has(i)
              ? '<button class="entry editor" data-value="' +
                i +
                '"><span class="grow">' +
                name +
                '</span>' +
                options[i][r.values[i]] +
                '</button>'
              : '',
          )
          .join(''),
    );
    bind(sheet, 'add', () => favorites(r));
    bind(sheet, 'edit', () => edit(r));
    bind(sheet, 'value', (i) => pick(i, r));
  }
  function edit(r: Recipe) {
    show(
      r.name,
      labels
        .map(
          (name, i) =>
            '<div class="entry editor"><button class="grow" data-check="' +
            i +
            '">' +
            check(r.included.has(i)) +
            name +
            '</button><button class="accent" data-value="' +
            i +
            '">' +
            options[i][r.values[i]] +
            ' ›</button></div>',
        )
        .join(''),
      () => detail(r),
    );
    bind(sheet, 'check', (i) => {
      if (!r.included.delete(i)) r.included.add(i);
      else r.draft.delete(i);
      render();
      edit(r);
    });
    bind(sheet, 'value', (i) => pick(i, r));
  }
  const grip = (name: string) =>
    '<button class="grip" aria-label="Move ' +
    name +
    '"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="round" stroke-width="2"><path d="M4 7h16M4 12h16M4 17h16"/></svg></button>';
  function groups(editing: boolean, r?: Recipe) {
    const seam = (l: number) =>
      r
        ? '<button class="flat" data-create="' +
          l +
          '">＋ Create ' +
          code(l, 0) +
          ' in new Layer ' +
          (l + 1) +
          '</button>'
        : '';
    return (
      '<div id="groups">' +
      layers
        .map((a, l) => {
          const add = (above: boolean) =>
            r && a.slots.length < 10
              ? '<button class="flat" data-' +
                (above ? 'above' : 'below') +
                '="' +
                l +
                '">＋ Add slot ' +
                (above ? 'above' : 'below') +
                ' in ' +
                layerName(l) +
                '</button>'
              : '';
          const name = layerName(l);
          const heading = editing
            ? '<label class="rename"><input maxlength="18" aria-label="Layer ' +
              (l + 1) +
              ' name" data-name="' +
              l +
              '" placeholder="Layer ' +
              (l + 1) +
              '" value="' +
              escapeName(a.name ?? '') +
              '"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 16L16 4l4 4L8 20H4zM13 7l4 4"/></svg></label>'
            : name;
          const pin =
            '<svg class="pin" aria-label="Pinned" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/></svg>';
          const rows = a.slots
            .map((s, j) => {
              const content =
                badge(l, j) +
                slotDot(l, j) +
                '<span class="grow">' +
                s.name +
                '</span>' +
                (j === a.active ? '<span class="accent">✓</span>' : '');
              const minus =
                '<button class="minus" data-remove="' +
                (l * 10 + j) +
                '" aria-label="Remove ' +
                code(l, j) +
                '"><span>−</span></button>';
              const insert =
                a.slots.length < 10
                  ? '<button class="between" data-insert="' +
                    (10 * l + j) +
                    '" aria-label="Insert before ' +
                    code(l, j) +
                    '"><span>+</span></button>'
                  : '';
              return editing
                ? '<div class="entry slot">' +
                    insert +
                    minus +
                    content +
                    grip(code(l, j)) +
                    '</div>'
                : '<button class="entry" data-assign="' +
                    (l * 10 + j) +
                    '">' +
                    content +
                    '</button>';
            })
            .join('');
          const create =
            editing && a.slots.length < 10
              ? '<button class="newslot" data-newslot="' +
                l +
                '"><span>+</span> Create ' +
                code(l, a.slots.length) +
                '</button>'
              : '';
          const newLayer = editing
            ? '<button class="newlayer" data-newlayer="' +
              (l + 1) +
              '">＋ Create ' +
              code(l + 1, 0) +
              ' in new Layer ' +
              (l + 2) +
              '</button>'
            : '';
          return (
            '<div class="group" ' +
            style(l) +
            '>' +
            title(heading, !editing ? '' : !l ? pin : layers.length > 2 ? grip(name) : '') +
            add(true) +
            '<div id="slots-' +
            l +
            '">' +
            rows +
            '</div>' +
            create +
            add(false) +
            seam(l + 1) +
            newLayer +
            '</div>'
          );
        })
        .join('') +
      '</div>'
    );
  }
  function favorites(r?: Recipe) {
    show(r ? 'Add to favorites' : 'Favorites', groups(false, r), r ? () => detail(r) : undefined);
    if (!r) {
      sheet.querySelector('h2')!.insertAdjacentHTML('afterend', '<button data-order>Edit</button>');
      bind(sheet, 'order', startOrder);
    }
    function finish(l: number, j: number) {
      layers[l].active = j;
      render();
      favorites(r);
      sheet
        .querySelector<HTMLElement>('[data-assign="' + (10 * l + j) + '"]')
        ?.scrollIntoView({ block: 'center' });
    }
    bind(sheet, 'assign', (n) => {
      const l = Math.floor(n / 10),
        j = n % 10,
        old = layers[l].slots[j];
      if (!r || old === r) {
        detail(old);
        return;
      }
      show(
        'Replace ' + code(l, j) + '?',
        '<p>' +
          old.name +
          ' → ' +
          r.name +
          '</p><button class="primary" data-confirm>Replace and activate</button>',
        () => favorites(r),
      );
      bind(sheet, 'confirm', () => {
        layers[l].slots[j] = r;
        finish(l, j);
      });
    });
    if (!r) return;
    bind(sheet, 'create', (l) => {
      layers.splice(l, 0, { id: layers.length, links: {}, slots: [r], active: 0, tile: false });
      finish(l, 0);
    });
    bind(sheet, 'above', (l) => {
      const a = layers[l];
      a.slots.unshift(r);
      remap(a, (j) => j + 1);
      finish(l, 0);
    });
    bind(sheet, 'below', (l) => {
      finish(l, layers[l].slots.push(r) - 1);
    });
  }
  function startOrder() {
    const saved = layers.map((a) => ({ ...a, links: { ...a.links }, slots: [...a.slots] }));
    const fromFavorites = sheet.open;
    const created: Recipe[] = [];
    function close(cancel: boolean) {
      if (cancel) layers.splice(0, layers.length, ...saved);
      else library.push(...created.filter((r) => layers.some((a) => a.slots.includes(r))));
      sheet.oncancel = null;
      history.replaceState(null, '', location.pathname + location.search);
      render();
      if (fromFavorites) favorites();
      else sheet.close();
    }
    function draw() {
      show('Favorites', groups(true));
      sheet
        .querySelector('header')!
        .insertAdjacentHTML('afterbegin', '<button data-cancel>Cancel</button>');
      bind(sheet, 'cancel', () => close(true));
      bind(sheet, 'close', () => close(false));
      sheet.oncancel = (e) => {
        e.preventDefault();
        close(true);
      };
      sheet.querySelectorAll<HTMLInputElement>('[data-name]').forEach((input) => {
        input.oninput = () => {
          layers[Number(input.dataset.name)].name = input.value;
        };
        input.onkeydown = (e) => {
          if (e.key === 'Enter') input.blur();
        };
      });
      function dismiss() {
        sheet.querySelector('.slotform')?.remove();
        sheet.querySelector('.creating')?.classList.remove('creating');
        sheet.querySelector('.confirming')?.classList.remove('confirming');
        sheet.querySelector('.delete')?.remove();
      }
      bind(sheet, 'remove', (n) => {
        const button = sheet.querySelector<HTMLElement>('[data-remove="' + n + '"]')!;
        const row = button.parentElement!;
        const open = row.classList.contains('confirming');
        dismiss();
        if (open) return;
        row.classList.add('confirming');
        row.insertAdjacentHTML('beforeend', '<button class="delete" data-discard>Remove</button>');
        bind(row, 'discard', () => {
          const a = layers[Math.floor(n / 10)],
            j = n % 10;
          a.slots.splice(j, 1);
          if (a.active === j) a.active = -1;
          else if (a.active > j) a.active--;
          for (const key of Object.keys(a.links).map(Number)) {
            if (a.links[key] === j) delete a.links[key];
            else if (a.links[key] > j) a.links[key]--;
          }
          draw();
        });
      });
      bind(sheet, 'newslot', (l) => create('newslot', l, l, layers[l].slots.length));
      bind(sheet, 'insert', (n) => create('insert', n, Math.floor(n / 10), n % 10));
      bind(sheet, 'newlayer', (l) => create('newlayer', l, l, 0));
      function create(kind: 'newslot' | 'insert' | 'newlayer', key: number, l: number, at: number) {
        const button = sheet.querySelector<HTMLElement>('[data-' + kind + '="' + key + '"]')!;
        const open = button.classList.contains('creating') && sheet.querySelector('.slotform');
        sheet.querySelector('.creating')?.classList.remove('creating');
        dismiss();
        if (open) return;
        button.classList.add('creating');
        const choices = [...library, ...created];
        const field =
          kind === 'newlayer'
            ? '<input aria-label="Layer name" maxlength="18" placeholder="Layer ' + (l + 1) + '">'
            : '';
        let serial = 1;
        while (choices.some((r) => r.name === 'Custom ' + serial)) serial++;
        const fallback = 'Custom ' + serial;
        const anchor = kind === 'insert' ? button.closest('.slot')! : button;
        anchor.insertAdjacentHTML(
          kind === 'insert' ? 'beforebegin' : 'afterend',
          '<form class="slotform">' +
            field +
            '<select aria-label="Recipe"><option value="-1">New empty recipe</option>' +
            choices.map((r, i) => '<option value="' + i + '">' + r.name + '</option>').join('') +
            '</select><input aria-label="Recipe name" maxlength="22" placeholder="' +
            fallback +
            '"><div class="line"><button type="button" data-dismiss>Cancel</button><button class="primary" type="submit">Create ' +
            code(l, at) +
            '</button></div></form>',
        );
        const form = sheet.querySelector<HTMLFormElement>('.slotform')!;
        const select = form.querySelector('select')!,
          input = form.querySelector<HTMLInputElement>('[aria-label="Recipe name"]')!;
        select.onchange = () => {
          input.hidden = select.value !== '-1';
        };
        bind(form, 'dismiss', dismiss);
        form.onsubmit = (e) => {
          e.preventDefault();
          let r = choices[Number(select.value)];
          if (!r) {
            r = recipe(escapeName(input.value.trim() || fallback), {});
            created.push(r);
          }
          if (kind === 'newlayer') {
            const name = form
              .querySelector<HTMLInputElement>('[aria-label="Layer name"]')!
              .value.trim();
            layers.splice(l, 0, {
              id: layers.length,
              name,
              slots: [r],
              active: 0,
              tile: false,
              links: {},
            });
          } else {
            const a = layers[l];
            a.slots.splice(at, 0, r);
            if (a.active >= at) a.active++;
            remap(a, (j) => (j >= at ? j + 1 : j));
          }
          draw();
          root.getElementById('slots-' + l)!.children[at].scrollIntoView({ block: 'center' });
        };
        form.scrollIntoView({ block: 'center' });
      }
      sortable('groups', (from, to) => {
        layers.splice(to + 1, 0, layers.splice(from + 1, 1)[0]);
        draw();
      });
      slotDrags(draw);
    }
    draw();
  }
  function moveSlot(source: number, index: number, target: number, at: number) {
    // Track assignments by slot, even when two slots reference the same recipe.
    const rows = layers.map((a) =>
      a.slots.map((recipe, j) => ({
        recipe,
        active: a.active === j,
        keys: Object.keys(a.links)
          .map(Number)
          .filter((k) => a.links[k] === j),
      })),
    );
    const moving = rows[source][index];
    if (source !== target && rows[target].length === 10) {
      rows[source][index] = rows[target][at];
      rows[target][at] = moving;
    } else {
      rows[source].splice(index, 1);
      rows[target].splice(at, 0, moving);
    }
    layers.forEach((a, l) => {
      if (l !== source && l !== target) return;
      for (const key of Object.keys(a.links).map(Number))
        if (a.links[key] >= 0) delete a.links[key];
      a.slots = rows[l].map((s) => s.recipe);
      a.active = rows[l].findIndex((s) => s.active);
      if (l === target && moving.active) a.active = at;
      rows[l].forEach((s, j) => s.keys.forEach((key) => (a.links[key] = j)));
    });
  }
  function slotDrags(draw: () => void) {
    const lists = layers.map((_, l) => root.getElementById('slots-' + l)!);
    lists.forEach((list, source) =>
      Array.from(list.children).forEach((node, index) => {
        const item = node as HTMLElement;
        const handle = item.querySelector<HTMLButtonElement>('.grip')!;
        function drop(target: number, at: number) {
          moveSlot(source, index, target, at);
          draw();
        }
        handle.onkeydown = (e) => {
          if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
          e.preventDefault();
          const up = e.key === 'ArrowUp';
          let target = source,
            at = index + (up ? -1 : 1);
          if (at < 0 || at >= list.children.length || e.shiftKey) {
            target += up ? -1 : 1;
            if (!lists[target]) return;
            at = up ? Math.min(9, lists[target].children.length) : 0;
          }
          drop(target, at);
          root
            .getElementById('slots-' + target)!
            .children[at].querySelector<HTMLButtonElement>('.grip')!
            .focus();
        };
        handle.onpointerdown = (e) => {
          if (!e.isPrimary || e.button !== 0) return;
          e.preventDefault();
          sheet.querySelector('.slotform')?.remove();
          handle.setPointerCapture(e.pointerId);
          const bounds = sheet.getBoundingClientRect();
          const head = sheet.querySelector('header')!.getBoundingClientRect().bottom;
          const origin = e.clientY + sheet.scrollTop;
          const ghost = item.cloneNode(true) as HTMLElement;
          const rect = item.getBoundingClientRect();
          ghost.classList.add('floating');
          ghost.style.width = rect.width + 'px';
          ghost.style.left = rect.left + 'px';
          ghost.style.top = rect.top + 'px';
          sheet.append(ghost);
          item.classList.add('vacant');
          let target = source,
            at = index,
            y = e.clientY,
            frame = 0;
          function clear() {
            sheet
              .querySelectorAll('.insert-before,.insert-after,.swap')
              .forEach((el) => el.classList.remove('insert-before', 'insert-after', 'swap'));
          }
          function update() {
            clear();
            ghost.style.transform = 'translateY(' + (y - e.clientY) + 'px)';
            target = lists.reduce(
              (best, el, l) => (y >= el.parentElement!.getBoundingClientRect().top ? l : best),
              0,
            );
            const dest = lists[target];
            const nodes = Array.from(dest.children);
            const full = source !== target && nodes.length === 10;
            const local = y - dest.getBoundingClientRect().top;
            const height = rect.height;
            if (full) {
              at = Math.max(0, Math.min(9, Math.floor(local / height)));
              nodes[at].classList.add('swap');
            } else {
              let gap = Math.max(0, Math.min(nodes.length, Math.round(local / height)));
              if (target === source) {
                const shift = Math.round((y + sheet.scrollTop - origin) / height);
                gap = Math.max(0, Math.min(nodes.length, index + shift + (shift > 0 ? 1 : 0)));
              }
              at = gap - (target === source && gap > index ? 1 : 0);
              if (nodes[gap]) nodes[gap].classList.add('insert-before');
              else (nodes.at(-1) ?? dest).classList.add('insert-after');
            }
            ghost.style.setProperty('--c', color(target));
            ghost.querySelector('.code')!.outerHTML = badge(target, at);
          }
          function tick() {
            const speed = y < head + 42 ? -9 : y > bounds.bottom - 50 ? 9 : 0;
            if (speed) {
              sheet.scrollTop += speed;
              update();
            }
            frame = requestAnimationFrame(tick);
          }
          handle.onpointermove = (event) => {
            y = event.clientY;
            update();
            if (!frame) frame = requestAnimationFrame(tick);
          };
          function end(event: PointerEvent) {
            if (event.pointerId !== e.pointerId) return;
            cancelAnimationFrame(frame);
            handle.onpointermove = handle.onpointerup = handle.onlostpointercapture = null;
            clear();
            ghost.remove();
            item.classList.remove('vacant');
            if (event.type === 'pointerup' && (source !== target || index !== at)) drop(target, at);
          }
          handle.onpointerup = handle.onlostpointercapture = end;
        };
      }),
    );
  }
  function sortable(id: string, move: (from: number, to: number) => void) {
    const list = root.getElementById(id)!;
    const skip = id === 'groups' ? 1 : 0;
    const items = Array.from(list.children).slice(skip) as HTMLElement[];
    if (items.length < 2) return;
    items.forEach((item, from) => {
      const handle = item.querySelector<HTMLButtonElement>('.grip')!;
      handle.onkeydown = (e) => {
        if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return;
        e.preventDefault();
        const to = from + (e.key === 'ArrowUp' ? -1 : 1);
        if (!items[to]) return;
        move(from, to);
        root
          .getElementById(id)!
          .children[to + skip].querySelector<HTMLButtonElement>('.grip')!
          .focus();
      };
      handle.onpointerdown = (e) => {
        if (!e.isPrimary || e.button !== 0) return;
        e.preventDefault();
        sheet.querySelector('.slotform')?.remove();
        handle.setPointerCapture(e.pointerId);
        const scroller = list.closest('dialog') ?? document.documentElement;
        const bounds =
          scroller === sheet ? sheet.getBoundingClientRect() : { top: 0, bottom: innerHeight };
        const origin = e.clientY + scroller.scrollTop;
        const distances = items.map((node) => node.offsetTop - item.offsetTop);
        let y = e.clientY,
          to = from,
          frame = 0;
        item.classList.add('lift');
        function update() {
          const delta = Math.max(
            distances[0],
            Math.min(distances[items.length - 1], y + scroller.scrollTop - origin),
          );
          to = distances.reduce(
            (best, d, i) => (Math.abs(d - delta) < Math.abs(distances[best] - delta) ? i : best),
            from,
          );
          items.forEach((node, i) => {
            const offset =
              i === from
                ? delta
                : i > from && i <= to
                  ? -item.offsetHeight
                  : i < from && i >= to
                    ? item.offsetHeight
                    : 0;
            node.style.transform = 'translateY(' + offset + 'px)';
          });
        }
        function tick() {
          const step = y < bounds.top + 104 ? -9 : y > bounds.bottom - 54 ? 9 : 0;
          if (step && (step > 0 ? to < items.length - 1 : to > 0)) {
            scroller.scrollTop += step;
            update();
          }
          frame = requestAnimationFrame(tick);
        }
        handle.onpointermove = (event) => {
          y = event.clientY;
          update();
          if (!frame) frame = requestAnimationFrame(tick);
        };
        function end(event: PointerEvent) {
          if (event.pointerId !== e.pointerId) return;
          cancelAnimationFrame(frame);
          handle.onpointermove = handle.onpointerup = handle.onlostpointercapture = null;
          item.classList.remove('lift');
          items.forEach((node) => (node.style.transform = ''));
          if (event.type === 'pointerup' && to !== from) move(from, to);
        }
        handle.onpointerup = handle.onlostpointercapture = end;
      };
    });
  }

  const positions = ['Fn1', 'A', 'B', 'C', '1', '2', 'Fn2', 'Fn3', 'Fn4', 'D', 'E', '3'];
  const banks = [
    { name: 'Shortcut button', keys: [0, 6, 7, 8] },
    { name: 'Dial', keys: [1, 2, 3, 9, 10] },
    { name: 'Switch', keys: [4, 5, 11] },
  ];
  let editingControls = location.hash === '#controls-edit';
  let picker: number | null = null,
    removing = -1,
    returnY = 0;
  const assigned = (n: number) => layers.findIndex((a) => n in a.links);
  const controlName = (n: number) =>
    positions[n].startsWith('Fn')
      ? positions[n]
      : banks.find((b) => b.keys.includes(n))!.name + ' ' + positions[n];
  if (!fresh) {
    layers[2].links = { 0: -2, 4: -1, 5: 0 };
    layers[1].links = { 1: 0, 2: 1, 3: 2 };
  }
  function remap(a: Layer, index: (j: number) => number) {
    for (const [key, j] of Object.entries(a.links)) if (j >= 0) a.links[+key] = index(j);
  }
  function useControl(n: number) {
    const l = layers.findIndex((a) => n in a.links);
    if (l < 0) return;
    const a = layers[l],
      j = a.links[n];
    if (j === -2) step(l, 1);
    else {
      a.active = j;
      render();
    }
  }
  function controls() {
    const groups = banks
      .map(({ name, keys }, i) => {
        const visible = keys.filter((n) => assigned(n) >= 0);
        if (!visible.length) return '';
        return (
          title(name) +
          '<div class="bank" id="bank-' +
          i +
          '">' +
          visible
            .map((n) => {
              const l = assigned(n),
                a = layers[l],
                j = a.links[n];
              const target = j === -2 ? 'Next slot' : j === -1 ? 'Off' : a.slots[j].name;
              const minus =
                '<button class="minus" data-minus="' +
                n +
                '" aria-label="Remove ' +
                controlName(n) +
                '"><span>−</span></button>';
              const end =
                removing === n
                  ? '<button class="delete" data-delete="' + n + '">Delete</button>'
                  : editingControls
                    ? visible.length > 1
                      ? grip(controlName(n))
                      : ''
                    : '';
              return (
                '<div class="entry mapping" ' +
                style(l) +
                '>' +
                (editingControls ? minus : '') +
                '<button data-use="' +
                n +
                '" class="press ' +
                (j === a.active ? 'lit' : '') +
                '">' +
                positions[n] +
                '</button>' +
                '<button class="grow line" data-map="' +
                n +
                '"><span class="grow"><small class="accent">' +
                layerName(l) +
                '</small>' +
                target +
                '</span>' +
                (removing === n ? '' : badge(l, j === -2 ? a.active : j)) +
                (editingControls ? '' : '<span class="dim">›</span>') +
                '</button>' +
                end +
                '</div>'
              );
            })
            .join('') +
          '</div>'
        );
      })
      .join('');
    return (
      '<button class="addcontrol" data-addcontrol><span>+</span> Add Control</button>' +
      groups +
      title('Image quality') +
      [4, 1, 3].map(row).join('')
    );
  }
  function bindControls() {
    function open(n: number) {
      returnY = scrollY;
      removing = -1;
      picker = n;
      window.scrollTo(0, 0);
      render();
    }
    bind(main, 'addcontrol', () => open(-1));
    bind(main, 'map', open);
    bind(main, 'use', editingControls ? open : useControl);
    bind(main, 'minus', (n) => {
      removing = removing === n ? -1 : n;
      render();
    });
    bind(main, 'delete', (n) => {
      delete layers[assigned(n)].links[n];
      removing = -1;
      render();
    });
    if (editingControls && removing === -1)
      banks.forEach(({ keys }, i) => {
        if (!root.getElementById('bank-' + i)) return;
        sortable('bank-' + i, (from, to) => {
          const visible = keys.filter((n) => assigned(n) >= 0);
          visible.splice(to, 0, visible.splice(from, 1)[0]);
          keys.splice(0, keys.length, ...visible, ...keys.filter((n) => assigned(n) < 0));
          render();
        });
      });
  }
  let adding = false;
  function controlPicker(n: number) {
    if (n === -1) adding = true;
    const header =
      '<header><button data-return>‹ Back</button><h2>' +
      (n < 0 ? 'Choose Control' : 'Choose Action') +
      '</h2><button data-exit>Cancel</button></header>';
    const options =
      n < 0
        ? banks
            .map(
              ({ name, keys }) =>
                title(name) +
                keys
                  .map((k) => {
                    const l = assigned(k);
                    return (
                      '<button class="entry" data-key="' +
                      k +
                      '"><span class="grow">' +
                      controlName(k) +
                      '</span>' +
                      (l < 0
                        ? ''
                        : badge(
                            l,
                            layers[l].links[k] === -2 ? layers[l].active : layers[l].links[k],
                          )) +
                      ' ›</button>'
                    );
                  })
                  .join(''),
            )
            .join('')
        : '<div class="chosen">' +
          controlName(n) +
          '</div>' +
          layers
            .map((a, l) => {
              const choices = [
                ...(banks[0].keys.includes(n) ? [-2] : []),
                -1,
                ...a.slots.map((_, j) => j),
              ];
              return (
                title(layerName(l)) +
                choices
                  .map(
                    (j) =>
                      '<button class="entry" ' +
                      style(l) +
                      ' data-link="' +
                      (l * 12 + j + 2) +
                      '">' +
                      (j >= 0 ? badge(l, j) : '') +
                      '<span class="grow">' +
                      (j === -2 ? 'Next slot' : j === -1 ? 'Off' : a.slots[j].name) +
                      '</span>' +
                      (a.links[n] === j ? '✓' : '') +
                      '</button>',
                  )
                  .join('')
              );
            })
            .join('');
    main.innerHTML = '<div class="picker">' + header + options + '</div>';
    function exitPicker() {
      picker = null;
      adding = false;
      render();
      window.scrollTo(0, returnY);
    }
    bind(main, 'return', () => {
      if (adding && n >= 0) {
        picker = -1;
        render();
        window.scrollTo(0, 0);
      } else exitPicker();
    });
    bind(main, 'exit', exitPicker);
    bind(main, 'key', (k) => {
      picker = k;
      render();
      window.scrollTo(0, 0);
    });
    bind(main, 'link', (k) => {
      layers.forEach((a) => delete a.links[n]);
      layers[Math.floor(k / 12)].links[n] = (k % 12) - 2;
      exitPicker();
      main
        .querySelector<HTMLElement>('[data-use="' + n + '"]')
        ?.scrollIntoView({ block: 'nearest' });
    });
  }
  if (location.hash === '#edited' && !fresh) finish[0].draft.set(4, 5);
  render();
  if (location.hash === '#edit') startOrder();
}
