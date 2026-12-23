import { useEffect, useSyncExternalStore } from 'react';

let due = false;
const listeners = new Set<() => void>();

export function publishSleepDue(value: boolean) {
  if (due === value) return;
  due = value;
  for (const listener of listeners) listener();
}

export function useSleepNotice(value: boolean) {
  useEffect(() => {
    publishSleepDue(value);
    return () => publishSleepDue(false);
  }, [value]);
}

export function useSleepDue() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => due,
    () => false,
  );
}
