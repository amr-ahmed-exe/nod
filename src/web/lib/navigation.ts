import { uiText } from './chat-language';
import { phoneLayoutQuery } from './phone-query';

export { phoneLayoutQuery };

export const sidebarItems = [
  { path: '/', label: () => uiText('nav.chat'), key: '1' },
  { path: '/artifacts', label: () => uiText('nav.artifacts'), key: '7' },
  { path: '/tasks', label: () => uiText('nav.scheduled'), key: '2' },
  { path: '/apps', label: () => uiText('nav.apps'), key: '3' },
  { path: '/channels', label: () => uiText('nav.channels'), key: '4' },
  { path: '/usage', label: () => uiText('section.usage'), key: '5' },
  { path: '/vault', label: () => uiText('section.vault'), key: '6' },
  { path: '/jobs', label: () => uiText('nav.jobs'), key: '8' },
] as const;

export const chatListPath = '/chats';
const phoneStartedKey = 'nod.phone-started';

type NavigationGuard = (path: string, proceed: () => void) => boolean;
const navigationGuards: NavigationGuard[] = [];
let committedNavigation = false;
const historyObservers = new WeakMap<History, { listeners: Set<() => void>; stop(): void }>();

export function guardNavigation(guard: NavigationGuard) {
  navigationGuards.push(guard);
  return () => {
    const index = navigationGuards.indexOf(guard);
    if (index >= 0) navigationGuards.splice(index, 1);
  };
}

function allowed(path: string, proceed: () => void, guards = [...navigationGuards]): boolean {
  const guard = guards.at(-1);
  if (!guard) return true;
  const rest = guards.slice(0, -1);
  const next = () => {
    if (allowed(path, proceed, rest)) proceed();
  };
  return guard(path, next) && allowed(path, proceed, rest);
}

function navigationIndex() {
  return typeof window.history.state?.nodNavigationIndex === 'number'
    ? (window.history.state.nodNavigationIndex as number)
    : 0;
}

function observeHistory(listener: () => void) {
  const history = window.history;
  let observers = historyObservers.get(history);
  if (!observers) {
    const listeners = new Set<() => void>();
    const pushState = history.pushState;
    const replaceState = history.replaceState;
    const push: History['pushState'] = (state, unused, url) => {
      pushState.call(history, { ...state, nodNavigationIndex: navigationIndex() + 1 }, unused, url);
      for (const observer of listeners) observer();
    };
    const replace: History['replaceState'] = (state, unused, url) => {
      replaceState.call(
        history,
        {
          ...state,
          nodNavigationIndex:
            typeof state?.nodNavigationIndex === 'number'
              ? state.nodNavigationIndex
              : navigationIndex(),
        },
        unused,
        url,
      );
      for (const observer of listeners) observer();
    };
    history.pushState = push;
    history.replaceState = replace;
    observers = {
      listeners,
      stop() {
        if (history.pushState === push) history.pushState = pushState;
        if (history.replaceState === replace) history.replaceState = replaceState;
        historyObservers.delete(history);
      },
    };
    historyObservers.set(history, observers);
  }
  observers.listeners.add(listener);
  return () => {
    if (!observers.listeners.delete(listener)) return;
    if (!observers.listeners.size) observers.stop();
  };
}

export function replaceNavigation(path: string) {
  window.history.replaceState(
    { ...window.history.state, nodNavigationIndex: navigationIndex() },
    '',
    path,
  );
  committedNavigation = true;
  window.dispatchEvent(new PopStateEvent('popstate'));
  committedNavigation = false;
}

export function subscribeNavigation(listener: () => void) {
  let index = navigationIndex();
  let restoring = false;
  let accepted = false;
  let current = window.location.pathname + window.location.search + window.location.hash;
  window.history.replaceState({ ...window.history.state, nodNavigationIndex: index }, '');
  const stopObserving = observeHistory(() => {
    index = navigationIndex();
    current = window.location.pathname + window.location.search + window.location.hash;
  });
  const update = () => {
    const next = window.location.pathname + window.location.search + window.location.hash;
    const nextIndex = navigationIndex();
    if (restoring) {
      restoring = false;
      return;
    }
    if (!accepted && !committedNavigation && next !== current && navigationGuards.length) {
      const distance = nextIndex - index;
      const proceed = () => {
        accepted = true;
        if (distance) window.history.go(distance);
        else replaceNavigation(next);
      };
      if (!allowed(next, proceed)) {
        if (distance) {
          restoring = true;
          window.history.go(-distance);
        } else {
          window.history.replaceState(
            { ...window.history.state, nodNavigationIndex: index },
            '',
            current,
          );
        }
        return;
      }
    }
    accepted = false;
    index = nextIndex;
    current = next;
    listener();
  };
  window.addEventListener('popstate', update);
  return () => {
    window.removeEventListener('popstate', update);
    stopObserving();
  };
}

export function navigate(path: string, arrived?: () => void) {
  if (window.location.pathname + window.location.search + window.location.hash === path) {
    arrived?.();
    return;
  }
  const proceed = () => {
    window.history.pushState(
      {
        nodNavigationIndex: navigationIndex() + 1,
        nodFrom: window.location.pathname,
      },
      '',
      path,
    );
    committedNavigation = true;
    window.dispatchEvent(new PopStateEvent('popstate'));
    committedNavigation = false;
    arrived?.();
  };
  if (allowed(path, proceed)) proceed();
}

export const arrivedByLink = () => committedNavigation;

export function redirectNavigation(path: string) {
  const proceed = () => replaceNavigation(path);
  if (allowed(path, proceed)) proceed();
}

export function confirmNavigation(proceed: () => void) {
  if (allowed('', proceed)) proceed();
}

export function backTo(path: string) {
  if (window.history.state?.nodFrom === path) window.history.back();
  else redirectNavigation(path);
}

export const goToList = () => backTo(chatListPath);

export function leaveSettings(path: string) {
  if (window.history.state?.nodFrom === path && window.matchMedia?.(phoneLayoutQuery).matches)
    window.history.back();
  else navigate(path);
}

export function seedChatList() {
  if (!window.matchMedia?.(phoneLayoutQuery).matches) return;
  try {
    if (window.sessionStorage.getItem(phoneStartedKey)) return;
    window.sessionStorage.setItem(phoneStartedKey, '1');
  } catch {
    return;
  }
  if (window.location.pathname !== '/') return;
  window.history.replaceState(
    { ...window.history.state, nodNavigationIndex: navigationIndex() },
    '',
    chatListPath,
  );
}

export { isEditingTarget } from './focus';

export function isPrimaryModifier(
  event: Pick<KeyboardEvent, 'metaKey' | 'ctrlKey'>,
  mac = /Mac|iPhone|iPad/.test(navigator.platform),
) {
  return mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

export function navigationShortcut(
  event: Pick<
    KeyboardEvent,
    'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'key' | 'repeat' | 'isComposing'
  >,
  mac = /Mac|iPhone|iPad/.test(navigator.platform),
) {
  if (
    !isPrimaryModifier(event, mac) ||
    event.shiftKey ||
    event.altKey ||
    event.repeat ||
    event.isComposing
  )
    return null;
  const key = event.key.toLowerCase();
  if (key === 'b') return { type: 'sidebar' } as const;
  const item = sidebarItems.find((entry) => entry.key === key);
  return item ? ({ type: 'navigate', path: item.path } as const) : null;
}

export function shortcutLabel(key: string, mac = /Mac|iPhone|iPad/.test(navigator.platform)) {
  return `${mac ? '⌘' : 'Ctrl+'}${key.toUpperCase()}`;
}

export function returnToChat(
  event?: Pick<
    MouseEvent,
    'button' | 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey' | 'preventDefault'
  >,
) {
  if (event && (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey))
    return;
  let canClose = false;
  try {
    if (
      window.opener &&
      !window.opener.closed &&
      window.opener.location.origin === window.location.origin
    ) {
      window.opener.focus();
      canClose = true;
    }
  } catch {}
  if (!canClose) {
    if (!event) window.location.replace('/');
    return;
  }
  event?.preventDefault();
  try {
    window.close();
  } catch {}
  window.setTimeout(() => {
    if (!window.closed) window.location.replace('/');
  }, 0);
}
