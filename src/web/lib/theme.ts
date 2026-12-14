import type { AccountTheme } from '../../shared/account';
import { changeTheme } from './theme-state';
import { analyticsForCurrentSession } from './analytics';
export {
  applyAccountTheme,
  initializeTheme,
  currentTheme,
  isDarkTheme,
  subscribeTheme,
} from './theme-state';
export function setTheme(theme: AccountTheme) {
  return changeTheme(theme, analyticsForCurrentSession());
}
