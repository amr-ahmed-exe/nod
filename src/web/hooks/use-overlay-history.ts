import { useCallback, useEffect, useRef } from 'react';

export function useOverlayHistory(active: boolean, onClose: () => void) {
  const close = useRef(onClose);
  close.current = onClose;
  const pushed = useRef(false);
  useEffect(() => {
    if (!active) return;
    window.history.pushState({ nodOverlay: true }, '');
    pushed.current = true;
    const leave = () => {
      if (window.history.state?.nodOverlay) return;
      pushed.current = false;
      close.current();
    };
    window.addEventListener('popstate', leave);
    return () => {
      window.removeEventListener('popstate', leave);
      if (pushed.current && window.history.state?.nodOverlay) window.history.back();
      pushed.current = false;
    };
  }, [active]);
  return useCallback((after?: () => void) => {
    if (!pushed.current) {
      close.current();
      after?.();
      return;
    }
    if (after) window.addEventListener('popstate', after, { once: true });
    window.history.back();
  }, []);
}
