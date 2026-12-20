import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { runInPage } from './page.js';

class FakeElement {
  constructor(tag, attributes = {}, extra = {}) {
    this.tagName = tag.toUpperCase();
    this.attributes = attributes;
    this.id = attributes.id ?? '';
    this.isConnected = true;
    this.isContentEditable = false;
    Reflect.set(this, 'innerText', extra.text ?? '');
    this.textContent = extra.text ?? '';
    this.labels = extra.labels ?? [];
    this.form = extra.form ?? null;
    this.value = extra.value ?? '';
    this.clicked = 0;
    Object.assign(this, extra.props ?? {});
  }

  getAttribute(name) {
    return this.attributes[name] ?? null;
  }

  hasAttribute(name) {
    return name in this.attributes;
  }

  getBoundingClientRect() {
    return { width: 10, height: 10 };
  }

  closest(selector) {
    if (selector === 'form') return this.form;
    if (selector === 'a[href]') return this instanceof FakeAnchor ? this : (this.anchor ?? null);
    return null;
  }

  scrollIntoView() {}

  click() {
    this.clicked += 1;
  }
}

class FakeInput extends FakeElement {
  constructor(attributes, extra = {}) {
    super('input', attributes, extra);
    this.type = attributes.type ?? 'text';
  }
}

class FakeAnchor extends FakeElement {
  constructor(href, text) {
    super('a', { href }, { text });
    this.href = href;
  }
}

class FakeTextArea extends FakeElement {
  constructor(attributes = {}) {
    super('textarea', attributes);
  }
}

class FakeSelect extends FakeElement {
  constructor(attributes = {}) {
    super('select', attributes);
  }
}

function install(page) {
  Object.assign(globalThis, {
    HTMLElement: FakeElement,
    HTMLInputElement: FakeInput,
    HTMLAnchorElement: FakeAnchor,
    HTMLTextAreaElement: FakeTextArea,
    HTMLSelectElement: FakeSelect,
    getComputedStyle: () => ({ visibility: 'visible', display: 'block' }),
    document: {
      title: 'Page',
      body: { innerText: page.text ?? 'Hello' },
      querySelectorAll: () => page.elements,
    },
    location: { href: page.url ?? 'https://example.com/', origin: 'https://example.com' },
  });
}

describe('what the page shows to Nod', () => {
  beforeEach(() => {
    delete globalThis.nodRefs;
  });

  afterEach(() => {
    for (const name of [
      'HTMLElement',
      'HTMLInputElement',
      'HTMLAnchorElement',
      'HTMLTextAreaElement',
      'HTMLSelectElement',
      'getComputedStyle',
      'document',
      'location',
      'nodRefs',
    ]) {
      delete globalThis[name];
    }
  });

  it('leaves out fields for passwords and codes, including by placeholder, label and autocomplete', () => {
    const labelled = new FakeInput({ id: 'x1' }, { labels: [{ textContent: 'Your PIN' }] });
    const hidden = [
      new FakeInput({ type: 'password' }),
      new FakeInput({ autocomplete: 'one-time-code' }),
      new FakeInput({ autocomplete: 'section-a one-time-code' }),
      new FakeInput({ placeholder: 'Enter the verification code' }),
      new FakeInput({ placeholder: 'One-time code' }),
      new FakeInput({ title: 'Security code' }),
      new FakeInput({ name: 'cc-number' }),
      new FakeInput({ autocomplete: 'cc-number' }),
      new FakeInput({ name: 'api_key' }),
      labelled,
    ];
    const visible = new FakeInput({ placeholder: 'Search the store', name: 'q' });
    install({ elements: [...hidden, visible] });
    const result = runInPage('snapshot', {});
    expect(result.controls.map((control) => control.label)).toEqual(['Search the store']);
  });

  it('leaves out short numeric inputs whatever language the page is in and says a secret field is present', () => {
    const code = new FakeInput({ inputmode: 'numeric', maxlength: '6', placeholder: 'ـــــــ' });
    const quantity = new FakeInput({ inputmode: 'numeric', maxlength: '2', placeholder: 'الكمية' });
    const search = new FakeInput({ placeholder: 'بحث', name: 'q' });
    install({ elements: [code, quantity, search] });
    const result = runInPage('snapshot', {});
    expect(result.controls.map((control) => control.label)).toEqual(['الكمية', 'بحث']);
    expect(result.secretField).toBe(true);
    install({ elements: [search] });
    expect(runInPage('snapshot', {}).secretField).toBe(false);
  });

  it('keeps the line breaks of the page text so a lone number stays on its own line', () => {
    install({ elements: [], text: 'Sign in\n\n  482913  \nresend   code' });
    expect(runInPage('snapshot', {}).text).toBe('Sign in\n482913\nresend code');
  });

  it('cuts a long page at a large limit and says so', () => {
    install({ elements: [], text: 'word '.repeat(30000) });
    const result = runInPage('snapshot', {});
    expect(result.text.length).toBe(100000);
    expect(result.textCutOff).toBe(true);
    install({ elements: [], text: 'short' });
    expect(runInPage('snapshot', {}).textCutOff).toBe(false);
  });

  it('refuses a click when the link it leads to changed since the card', () => {
    const link = new FakeAnchor('https://www.iana.org/domains/example', 'More information');
    install({ elements: [link] });
    runInPage('snapshot', {});
    const approved = {
      ref: '@c:e1',
      expectedUrl: 'https://example.com/',
      expectedRole: 'a',
      expectedLabel: 'More information',
      expectedHref: 'https://www.iana.org/domains/example',
      expectedForm: null,
      expectedMethod: '',
    };
    link.href = 'https://evil.example/collect';
    const refused = runInPage('click', approved);
    expect(refused.error).toMatch(/^STALE_REF: The link or form/);
    expect(link.clicked).toBe(0);
    link.href = 'https://www.iana.org/domains/example';
    expect(runInPage('click', approved).ok).toBe(true);
    expect(link.clicked).toBe(1);
  });

  it('refuses a step on a control that gained a form target after the card', () => {
    const form = {
      getAttribute: (name) => (name === 'action' ? '/pay' : null),
      method: 'post',
    };
    const button = new FakeElement('button', {}, { text: 'Send', form });
    install({ elements: [button] });
    runInPage('snapshot', {});
    const refused = runInPage('click', {
      ref: '@c:e1',
      expectedUrl: 'https://example.com/',
      expectedRole: 'button',
      expectedLabel: 'Send',
      expectedHref: null,
      expectedForm: null,
      expectedMethod: '',
    });
    expect(refused.error).toMatch(/^STALE_REF/);
    const approved = runInPage('click', {
      ref: '@c:e1',
      expectedUrl: 'https://example.com/',
      expectedRole: 'button',
      expectedLabel: 'Send',
      expectedHref: null,
      expectedForm: 'https://example.com/pay',
      expectedMethod: 'post',
    });
    expect(approved.ok).toBe(true);
  });
});
