import { useState, type ReactNode } from 'react';
import type { useModelSignIn } from '../hooks/use-models';
import { useOnboardingText } from '../pages/onboarding/text';
import { ExternalLink } from './icons';
import { Button, Field, Input } from './ui';

export function BrowserSignIn({
  flow,
  disabled,
  children,
}: {
  flow: ReturnType<typeof useModelSignIn>;
  disabled: boolean;
  children: ReactNode;
}) {
  const t = useOnboardingText();
  const [callback, setCallback] = useState('');
  return (
    <>
      <p>{t('brain.waiting_browser')}</p>
      <div className="model-service-actions">
        <Button type="button" variant="secondary" size="sm" onClick={flow.reopen}>
          {t('brain.open_sign_in')}
          <ExternalLink size={16} />
        </Button>
        {children}
      </div>
      <details className="model-details">
        <summary>{t('brain.browser_stayed')}</summary>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void flow.complete(callback);
          }}
        >
          <Field label={t('brain.callback_url')}>
            <Input
              value={callback}
              autoComplete="off"
              disabled={disabled}
              onChange={(event) => setCallback(event.target.value)}
              required
              type="url"
              dir="ltr"
            />
          </Field>
          <Button type="submit" size="sm" disabled={disabled || !callback.trim()}>
            {t('brain.complete_sign_in')}
          </Button>
        </form>
      </details>
    </>
  );
}
