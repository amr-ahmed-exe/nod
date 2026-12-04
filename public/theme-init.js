(() => {
  let theme;
  try {
    theme = localStorage.getItem('nod.theme');
    if (theme === 'catppuccin-mocha') {
      theme = 'cmlk';
      localStorage.setItem('nod.theme', 'cmlk');
    }
  } catch {}
  if (
    theme !== 'light' &&
    theme !== 'dark' &&
    theme !== 'amoled' &&
    theme !== 'semi-amoled' &&
    theme !== 'cmlk'
  )
    theme = window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  document.documentElement.dataset.theme = theme;
  document.documentElement.style.colorScheme = theme === 'light' ? 'light' : 'dark';
  const metaColor =
    theme === 'amoled'
      ? '#000000'
      : theme === 'semi-amoled'
        ? '#0b0c0e'
        : theme === 'cmlk'
          ? '#1e1e2e'
          : theme === 'dark'
            ? '#191919'
            : '#fafafa';
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', metaColor);
})();
