import { expect, test, vi } from 'vite-plus/test';
import { mountLayers } from './prototype';

test('inserting slots and layers preserves active recipes and their dial assignments', () => {
  const host = document.createElement('div');
  document.body.append(host);
  const root = host.attachShadow({ mode: 'open' });
  const click = (selector: string) => root.querySelector<HTMLButtonElement>(selector)!.click();
  const create = (selector: string) => {
    click(selector);
    root.querySelector<HTMLSelectElement>('select')!.value = '0';
    click('.slotform .primary');
  };
  const original = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollIntoView');
  const scroll = vi.spyOn(window, 'scrollTo').mockImplementation(() => {});
  Element.prototype.scrollIntoView = vi.fn();
  try {
    mountLayers(root);
    const dialog = root.querySelector('dialog')!;
    dialog.showModal = () => {
      dialog.open = true;
    };
    dialog.close = () => {
      dialog.open = false;
    };
    click('[data-order]');
    create('[data-insert="11"]');
    expect(root.querySelector('#slots-1 .entry:nth-child(2)')?.textContent).toContain('Soft fade');
    create('[data-newlayer="1"]');
    expect(root.querySelector('#slots-1 .code')?.textContent).toBe('C11');
    click('[data-close]');
    expect(root.querySelector('[data-swipe="2"]')?.textContent).toContain('Golden hour');
    click('[data-tab="3"]');
    expect(root.querySelector('[data-map="2"]')?.textContent).toContain('C23');
  } finally {
    scroll.mockRestore();
    if (original) Object.defineProperty(Element.prototype, 'scrollIntoView', original);
    else Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
    host.remove();
  }
});
