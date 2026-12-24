export function prepareIos() {
  const { standalone } = navigator as Navigator & { standalone?: boolean };
  if (standalone === undefined) return;
  const root = document.documentElement;
  root.dataset.ios = standalone ? 'app' : 'web';
  if (!standalone) return;
  const meta = document.querySelector<HTMLMetaElement>('meta[name="viewport"]');
  if (meta) meta.content += ', viewport-fit=cover';
  const viewport = window.visualViewport;
  if (!viewport) return;
  const fit = () => {
    const covered = viewport.scale < 1.01 && window.innerHeight - viewport.height > 120;
    root.toggleAttribute('data-keyboard', covered);
    if (!covered) {
      root.style.removeProperty('--app-height');
      return;
    }
    root.style.setProperty('--app-height', `${viewport.height}px`);
    if (document.querySelector('.app-shell')) window.scrollTo(0, 0);
  };
  viewport.addEventListener('resize', fit);
  viewport.addEventListener('scroll', fit);
}
