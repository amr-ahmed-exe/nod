export function runInPage(kind, data) {
  const registry = (globalThis.nodRefs ??= new Map());
  const sensitiveAutocomplete = /password|cc-|one-time-code/i;
  const sensitiveName =
    /(^|[^a-z])(password|passwd|pwd|passcode|otp|totp|hotp|2fa|mfa|cvv|cvc|cc[-_ ]?(num|number|csc|exp)|card[-_ ]?(num|number)|credit[-_ ]?card|security[-_ ]?code|verification[-_ ]?code|confirmation[-_ ]?code|auth(entication)?[-_ ]?code|sign[-_ ]?in[-_ ]?code|login[-_ ]?code|one[-_ ]?time)([^a-z]|$)/i;
  const sensitiveFieldName = /(^|[^a-z])(pin|token|secret|api[-_ ]?key)([^a-z]|$)/i;
  const pageTextLimit = 100000;
  const controlSelector =
    'a[href],button,input,textarea,select,[role="button"],[role="link"],[role="textbox"],[role="checkbox"],[role="menuitem"],[role="tab"]';

  const clean = (text) =>
    String(text || '')
      .replace(/\s+/g, ' ')
      .trim();
  const blocks = (text) =>
    String(text || '')
      .split('\n')
      .map((line) => line.replace(/[ \t\f\v\u00a0]+/g, ' ').trim())
      .filter(Boolean)
      .join('\n');
  const visibleText = (node) => {
    const text = node ? Reflect.get(node, 'innerText') : '';
    return typeof text === 'string' ? text : '';
  };
  const roleOf = (el) => el.getAttribute('role') || el.tagName.toLowerCase();
  const labelOf = (el) =>
    clean(
      el.getAttribute('aria-label') ||
        (el.isContentEditable ? '' : visibleText(el) || el.textContent || '') ||
        el.getAttribute('placeholder') ||
        el.getAttribute('name') ||
        '',
    ).slice(0, 120);
  const isField = (el) => el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement;
  const isSensitive = (el) => {
    if (el instanceof HTMLInputElement && el.type.toLowerCase() === 'password') return true;
    if (sensitiveAutocomplete.test(el.getAttribute('autocomplete') || '')) return true;
    const length = Number(el.getAttribute('maxlength'));
    if (
      isField(el) &&
      ['numeric', 'decimal'].includes((el.getAttribute('inputmode') || '').toLowerCase()) &&
      length >= 4 &&
      length <= 8
    )
      return true;
    const names = [
      el.getAttribute('name'),
      el.id,
      el.getAttribute('aria-label'),
      el.getAttribute('placeholder'),
      el.getAttribute('title'),
      ...Array.from(el.labels ?? [], (label) => label.textContent),
    ].filter((text) => typeof text === 'string');
    return (
      names.some((text) => sensitiveName.test(text)) ||
      (isField(el) && names.some((text) => sensitiveFieldName.test(text)))
    );
  };
  const isShown = (el) => {
    const rect = el.getBoundingClientRect();
    if (rect.width === 0 && rect.height === 0) return false;
    const style = getComputedStyle(el);
    return style.visibility !== 'hidden' && style.display !== 'none';
  };
  const fail = (code, reason) => ({ error: `${code}: ${reason}` });
  const find = (ref) => {
    const element = registry.get(ref)?.deref();
    return element instanceof HTMLElement && element.isConnected ? element : null;
  };

  if (kind === 'snapshot') {
    registry.clear();
    const controls = [];
    let secretField = false;
    for (const el of document.querySelectorAll(controlSelector)) {
      if (controls.length >= 120) break;
      if (!(el instanceof HTMLElement) || !isShown(el)) continue;
      if (isSensitive(el)) {
        secretField = true;
        continue;
      }
      const ref = `@c:e${controls.length + 1}`;
      registry.set(ref, new WeakRef(el));
      const field =
        el instanceof HTMLInputElement ||
        el instanceof HTMLTextAreaElement ||
        el instanceof HTMLSelectElement;
      controls.push({
        ref,
        role: roleOf(el),
        label: labelOf(el),
        value: field ? String(el.value || '').slice(0, 120) : undefined,
      });
    }
    const pageText = blocks(visibleText(document.body));
    return {
      title: document.title || '',
      url: location.href,
      origin: location.origin,
      text: pageText.slice(0, pageTextLimit),
      textCutOff: pageText.length > pageTextLimit,
      secretField,
      controls,
    };
  }

  const el = find(data.ref);
  if (!el) return fail('STALE_REF', 'Control is no longer on the page.');
  const anchor = el.closest('a[href]');
  const form = el.closest('form');

  const targetOf = () => {
    const actionAttribute =
      el.getAttribute('formaction') || (form ? form.getAttribute('action') : null);
    let formTarget = null;
    try {
      formTarget = new URL(actionAttribute ?? '', location.href).href;
    } catch {}
    return {
      href: anchor instanceof HTMLAnchorElement ? anchor.href : null,
      formTarget: form || el.hasAttribute('formaction') ? formTarget : null,
      method: form ? (el.getAttribute('formmethod') || form.method || 'get').toLowerCase() : null,
    };
  };
  const canonical = (value) => {
    if (typeof value !== 'string' || value === '') return null;
    try {
      return new URL(value).href;
    } catch {
      return value;
    }
  };

  if (kind === 'inspect') {
    return {
      url: location.href,
      role: roleOf(el),
      label: labelOf(el),
      sensitive: isSensitive(el),
      ...targetOf(),
    };
  }

  if (
    typeof data.expectedUrl !== 'string' ||
    typeof data.expectedRole !== 'string' ||
    typeof data.expectedLabel !== 'string'
  ) {
    return fail('POLICY_DENIED', 'A step must name the page and the control it was approved for.');
  }
  if (location.href !== data.expectedUrl) {
    return fail('STALE_REF', 'The page address changed since the approval.');
  }
  if (isSensitive(el)) return fail('POLICY_DENIED', 'Nod cannot use password or code fields.');
  if (roleOf(el) !== data.expectedRole) {
    return fail('STALE_REF', 'The control role changed since the approval.');
  }
  if (labelOf(el) !== data.expectedLabel) {
    return fail('STALE_REF', 'The control label changed since the approval.');
  }
  const target = targetOf();
  if (
    canonical(data.expectedHref) !== canonical(target.href) ||
    canonical(data.expectedForm) !== canonical(target.formTarget) ||
    (data.expectedMethod || null) !== (target.method || null)
  ) {
    return fail('STALE_REF', 'The link or form this control leads to changed since the approval.');
  }
  const done = () => ({ ok: true, url: location.href, title: document.title || '' });
  el.scrollIntoView({ block: 'center', inline: 'nearest' });

  if (kind === 'click') {
    el.click();
    return done();
  }
  if (kind === 'type') {
    const text = String(data.text ?? '');
    const field = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement;
    if (!field && !el.isContentEditable) {
      return fail('POLICY_DENIED', 'Nod can only type into text fields.');
    }
    el.focus();
    if (field) {
      const proto = (el instanceof HTMLInputElement ? HTMLInputElement : HTMLTextAreaElement)
        .prototype;
      Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, text);
      el.dispatchEvent(new Event('input', { bubbles: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
    } else {
      el.textContent = text;
      el.dispatchEvent(new Event('input', { bubbles: true }));
    }
    return done();
  }
  if (kind === 'press') {
    const key = String(data.key || 'Enter');
    el.focus();
    const allowed = el.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    );
    el.dispatchEvent(new KeyboardEvent('keyup', { key, bubbles: true }));
    if (
      key === 'Enter' &&
      allowed &&
      form &&
      !(el instanceof HTMLTextAreaElement) &&
      !el.isContentEditable
    ) {
      form.requestSubmit();
    }
    return done();
  }
  return fail('UNSUPPORTED', `Unknown page step ${String(kind)}.`);
}
