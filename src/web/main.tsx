import { accessReady } from './bootstrap';
import { interfaceReady } from './lib/chat-language';
import { configureAnalytics } from './lib/analytics';
import { sessionStore } from './lib/session';
import { phoneLayoutQuery, seedChatList } from './lib/navigation';
import { prepareIos } from './lib/ios';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App, loadWorkspace } from './app';
import { AppRoot } from './components/app-boundary';
import { DesktopTitlebar } from './components/desktop-toolbar';
import { desktopSettingsAvailable } from './lib/desktop';
import './components/dialog.css';
import './styles.css';
import './components/tabs.css';
import './components/model-failure.css';
import './components/private-entry.css';
import './theme.css';
import './tones.css';
import './pages/secondary-pages.css';
import './components/desktop-update-toast.css';
import './components/connect-row.css';
import './components/search-picker.css';
import './components/action-menu.css';
import './components/tooltip.css';
import './ios.css';

seedChatList();
prepareIos();
if (window.matchMedia?.(phoneLayoutQuery).matches)
  document.documentElement.dataset.focusInput ??= 'pointer';

let client: typeof import('./lib/analytics-client') | undefined;
let surveysReady = false;
let loading = false;

function currentAnalytics() {
  const { session } = sessionStore.getSnapshot();
  return session?.user ? session.analytics : undefined;
}

async function loadAnalytics() {
  loading = true;
  try {
    const { session } = sessionStore.getSnapshot();
    if (!client && session?.settings?.onboardingCompleted && location.pathname === '/')
      await loadWorkspace().catch(() => {});
    if (!currentAnalytics()?.enabled) return;
    client ??= await import('./lib/analytics-client');
    const next = currentAnalytics();
    if (next?.enabled && next.surveys && !surveysReady) {
      await client.loadSurveys();
      surveysReady = true;
      configureAnalytics(currentAnalytics());
    }
  } catch {
    if (!client) configureAnalytics(undefined);
  } finally {
    loading = false;
  }
}

function updateAnalytics() {
  const next = currentAnalytics();
  const needsSurveys = next?.surveys && !surveysReady;
  configureAnalytics(needsSurveys ? { ...next, surveys: false } : next);
  if (next?.enabled && !loading && (!client || needsSurveys)) void loadAnalytics();
}
sessionStore.subscribe(updateAnalytics);
updateAnalytics();

void Promise.allSettled([accessReady, interfaceReady]).then(() =>
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      {desktopSettingsAvailable() && <DesktopTitlebar />}
      <AppRoot>{(sessionState) => <App sessionState={sessionState} />}</AppRoot>
    </StrictMode>,
  ),
);
