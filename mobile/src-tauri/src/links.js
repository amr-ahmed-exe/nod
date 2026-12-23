(() => {
  const { protocol, hostname } = window.location;
  if (window !== window.top || !['http:', 'https:'].includes(protocol)) return;
  if (hostname === 'tauri.localhost') return;
  const outside = (value) => {
    try {
      const url = new URL(value, window.location.href);
      const opens = ['https:', 'http:', 'mailto:', 'tel:'].includes(url.protocol);
      return opens && url.origin !== window.location.origin ? url.href : null;
    } catch {
      return null;
    }
  };
  const { open } = window;
  window.open = (url, ...rest) => {
    const address = url ? outside(url) : null;
    if (!address) return open.call(window, url, ...rest);
    window.location.href = address;
    return null;
  };
  document.addEventListener('click', (event) => {
    if (event.defaultPrevented || !(event.target instanceof Element)) return;
    const link = event.target.closest('a[target="_blank"]');
    const address = link ? outside(link.href) : null;
    if (!address) return;
    event.preventDefault();
    window.location.href = address;
  });
})();
