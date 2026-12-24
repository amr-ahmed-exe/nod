import { useEffect, useState } from 'react';

export function deferred<T>(load: () => Promise<T>) {
  let loaded: T | undefined;
  let pending: Promise<T> | undefined;
  const preload = () =>
    (pending ??= load().then(
      (value) => (loaded = value),
      (cause) => {
        pending = undefined;
        throw cause;
      },
    ));
  function useDeferred(wanted: boolean, onError?: (cause: unknown) => void) {
    const [, setArrived] = useState(false);
    useEffect(() => {
      if (!wanted || loaded !== undefined) return;
      let mounted = true;
      preload().then(
        () => mounted && setArrived(true),
        (cause) => mounted && onError?.(cause),
      );
      return () => {
        mounted = false;
      };
    }, [wanted]);
    return loaded;
  }
  return { preload, useDeferred };
}

export function preloadWhenIdle(...loads: (() => Promise<unknown>)[]) {
  const run = () => {
    for (const load of loads) void load().catch(() => {});
  };
  if (typeof window.requestIdleCallback === 'function') {
    const handle = window.requestIdleCallback(run, { timeout: 2000 });
    return () => window.cancelIdleCallback(handle);
  }
  const handle = window.setTimeout(run, 1000);
  return () => window.clearTimeout(handle);
}
