export type EntryRole = 'password' | 'username' | 'code' | 'submit';

export interface EntryRequest {
  role: EntryRole;
  origin: string;
  limit: number;
  reset: boolean;
}

export const entryRefusals = {
  missing: 'There is no field in focus to fill.',
  frame: 'The field is in a frame that is not on the same website as the page, or that is hidden.',
  hidden: 'The field is not visible on the page.',
  covered: 'Something else covers the field on the page.',
  not_input: 'The page element is not an input box.',
  not_editable: 'The input box is disabled or read-only.',
  not_password: 'The password would go into an input box that is not a password field.',
  wrong_type: 'The input box is not a kind that takes this detail.',
  no_step: 'The field is not in a form or a small sign-in step.',
  split: 'The sign-in fields are not in the same form or the same sign-in step.',
  action_missing: 'The form has no address to send to.',
  action_origin: 'The form sends its details to a different website than the page.',
  submit_not_control: 'The submit element is not a button.',
  submit_elsewhere: 'The submit button is not in the same form as the fields.',
  frames_differ: 'The sign-in fields and the submit button are in different frames.',
} as const;

export type EntryRefusal = keyof typeof entryRefusals;

export function entryRefusal(code: unknown): string | undefined {
  return typeof code === 'string' && Object.hasOwn(entryRefusals, code)
    ? entryRefusals[code as EntryRefusal]
    : undefined;
}

export function entryRequest(
  role: EntryRole,
  origin: string,
  fieldCount: number,
  reset: boolean,
): EntryRequest {
  const address = new URL(origin);
  const local = ['localhost', '127.0.0.1', '[::1]'].includes(address.hostname);
  if (address.protocol !== 'https:' && !(address.protocol === 'http:' && local))
    throw new Error('Private entry works only on an https page. Nod filled nothing.');
  return {
    role,
    origin: address.origin,
    limit: Math.max(4, fieldCount + 2),
    reset,
  };
}

export const entryPage = `(node, request) => {
  if (request.reset) globalThis.__nodEntry = {};
  const state = (globalThis.__nodEntry ??= {});
  if (!node) return 'missing';
  const visible = (element) => {
    if (!element.isConnected || !element.checkVisibility({ checkVisibilityCSS: true, checkOpacity: true })) return false;
    if (element.closest('[inert], [aria-hidden="true"]')) return false;
    const rect = element.getBoundingClientRect();
    return rect.width >= 4 && rect.height >= 4;
  };
  const framed = () => {
    try {
      let view = window;
      while (view !== view.top) {
        const frame = view.frameElement;
        if (!frame || view.parent.location.origin !== request.origin || !visible(frame)) return false;
        view = view.parent;
      }
      return location.origin === request.origin;
    } catch {
      return false;
    }
  };
  if (!framed()) return 'frame';
  if (!visible(node)) return 'hidden';
  const rect = node.getBoundingClientRect();
  const hit = node.getRootNode().elementFromPoint?.(rect.left + rect.width / 2, rect.top + rect.height / 2);
  if (!hit || !(hit === node || node.contains(hit) || hit.closest('label')?.control === node)) return 'covered';
  const own = (form, name) => Object.getOwnPropertyDescriptor(HTMLFormElement.prototype, name).get.call(form);
  const sends = (address) => {
    if (!address) return 'action_missing';
    let url;
    try {
      url = new URL(address, document.baseURI);
    } catch {
      return 'action_missing';
    }
    return url.origin === request.origin ? '' : 'action_origin';
  };
  const fillable = (element) => element.tagName === 'INPUT' && !['hidden', 'submit', 'button', 'image', 'reset', 'checkbox', 'radio', 'file'].includes(element.type) && visible(element);
  const stepOf = (element) => {
    let step = null;
    for (let up = element.parentElement; up && up !== document.body && up !== document.documentElement; up = up.parentElement) {
      const inputs = [...up.querySelectorAll('input')].filter(fillable);
      if (inputs.length > request.limit || inputs.filter((input) => input.type === 'password').length > 1) break;
      step = up;
    }
    return step;
  };
  if (request.role === 'submit') {
    const control = node.closest('button, input[type="submit"], input[type="image"]');
    if (!control) return 'submit_not_control';
    if (!state.scope) return 'split';
    if (state.scope instanceof HTMLFormElement) {
      if (control.form !== state.scope) return 'submit_elsewhere';
      if (control.hasAttribute('formaction')) return sends(control.formAction);
    } else if (control.form || !state.scope.contains(control)) return 'submit_elsewhere';
    return '';
  }
  if (node.tagName !== 'INPUT') return 'not_input';
  if (node.disabled || node.readOnly) return 'not_editable';
  const type = node.type.toLowerCase();
  if (request.role === 'password' && type !== 'password') return 'not_password';
  if (request.role === 'username' && !['text', 'email', 'tel'].includes(type)) return 'wrong_type';
  if (request.role === 'code' && !['text', 'tel', 'number', 'password'].includes(type)) return 'wrong_type';
  const scope = node.form ?? stepOf(node);
  if (!scope) return 'no_step';
  if (state.scope && state.scope !== scope) return 'split';
  if (scope instanceof HTMLFormElement) {
    const refused = sends(own(scope, 'action'));
    if (refused) return refused;
  }
  state.scope = scope;
  return '';
}`;
