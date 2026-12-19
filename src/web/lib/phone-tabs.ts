import { chatListPath, goToList, navigate, replaceNavigation } from './navigation';

export function switchTab(path: string) {
  const current = window.location.pathname;
  if (current === path) return;
  if (path === chatListPath) goToList();
  else if (current === chatListPath) navigate(path);
  else replaceNavigation(path);
}
