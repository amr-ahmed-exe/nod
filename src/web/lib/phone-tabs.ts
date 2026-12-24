import { chatListPath, goToList, navigate, redirectNavigation } from './navigation';

export function switchTab(path: string) {
  const current = window.location.pathname;
  if (current === path) return;
  if (path === chatListPath) goToList();
  else if (current === chatListPath) navigate(path);
  else redirectNavigation(path);
}
