import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import './browser.css';
import { Monitor } from '../components/icons';
import { BrowserScreen } from '../components/browser-screen';
import { Loading, Notice } from '../components/ui';
import { useBrowserState } from '../hooks/use-browser-state';

export function BrowserWindow() {
  useInterfaceLanguage();
  const { data, error, browserStopped } = useBrowserState();
  return (
    <main className="browser-window">
      <header className="browser-window-heading">
        <div>
          <Monitor size={24} />
          <h1>{uiText('browser.title')}</h1>
        </div>
      </header>
      {error && <Notice>{error}</Notice>}
      {!data && !error && <Loading label={uiText('browser.opening')} />}
      <BrowserScreen data={data} onStopped={browserStopped} />
    </main>
  );
}
