import { useSyncExternalStore } from 'react';
import { phoneLayoutQuery } from '../lib/navigation';

function subscribe(change: () => void) {
  const media = window.matchMedia?.(phoneLayoutQuery);
  media?.addEventListener('change', change);
  return () => media?.removeEventListener('change', change);
}

export function usePhoneLayout() {
  return useSyncExternalStore(
    subscribe,
    () => window.matchMedia?.(phoneLayoutQuery).matches ?? false,
  );
}
