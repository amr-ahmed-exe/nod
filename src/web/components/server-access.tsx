import { useState, type FormEvent } from 'react';
import { EyeOff } from 'lucide-react';
import { connectToServer, sessionStore } from '../lib/session';
import { docsPageUrl } from '../../shared/app-links';
import { NodGlyph } from './motion';
import { Button, Field, Input, Notice } from './controls';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';
import type { ChatLanguage } from '../lib/language-store';

export { interfaceReady, showInterface } from '../lib/language-store';

export function ServerAccess({ onConnected }: { onConnected(): Promise<boolean> }) {
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useInterfaceLanguage();
  async function connect(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy || !key.trim()) return;
    setBusy(true);
    setError('');
    const failure = await connectToServer(key, onConnected);
    if (failure) setError(failure);
    else setKey('');
    setBusy(false);
  }
  return (
    <main className="server-access-page">
      <form
        method="post"
        className="server-access"
        aria-labelledby="server-access-title"
        onSubmit={(event) => void connect(event)}
      >
        <header className="server-access-header">
          <NodGlyph size={72} mode="still" />
          <h1 id="server-access-title">{uiText('access.title')}</h1>
          <p>{uiText('access.description')}</p>
        </header>
        <Field
          label={uiText('access.token')}
          hint={uiText('access.token_hint')}
        >
          <Input
            type="password"
            autoComplete="current-password"
            name="token"
            value={key}
            onChange={(event) => setKey(event.target.value)}
            required
            disabled={busy}
          />
        </Field>
        {error && <Notice>{error}</Notice>}
        <Button type="submit" disabled={busy || !key.trim()}>
          {busy ? uiText('access.connecting') : uiText('access.connect')}
        </Button>
        <p className="server-access-note">
          {uiText('access.private_note')}{' '}
          <a
            className="ob-link"
            href={docsPageUrl('deploy/self-host.mdx')}
            target="_blank"
            rel="noreferrer"
          >
            {uiText('access.guide')}
          </a>
        </p>
      </form>
    </main>
  );
}

export function AccessTemplate({ language }: { language: ChatLanguage }) {
  return (
    <>
      <template id={`access-${language}`}>
        <ServerAccess onConnected={sessionStore.refresh} />
      </template>
      <template id={`hide-token-${language}`}>
        <EyeOff size={18} aria-hidden="true" />
      </template>
      <template id={`access-error-${language}`}>
        <Notice>{null}</Notice>
      </template>
    </>
  );
}
