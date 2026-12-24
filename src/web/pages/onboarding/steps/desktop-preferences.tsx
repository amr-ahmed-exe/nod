import { useEffect, useRef, useState } from 'react';
import type { OnboardingStep } from '../../../../shared/onboarding';
import { OnboardingFrame } from '../frame';
import { Button, Notice } from '../../../components/ui';
import { analyticsForCurrentSession } from '../../../lib/analytics';
import { errorMessage } from '../../../lib/api';
import { desktopSetup, completeDesktopPreferences } from '../../../lib/desktop';
import { Messages } from '../motion';
import { useOnboardingText } from '../text';

export function DesktopPreferencesSetup({
  onReady,
  steps,
}: {
  onReady(): void;
  steps: readonly OnboardingStep[];
}) {
  const t = useOnboardingText();
  const [error, setError] = useState('');
  const [retry, setRetry] = useState(0);
  const ready = useRef(onReady);
  ready.current = onReady;
  const failed = useRef('');
  failed.current = t('preferences_failed');

  useEffect(() => {
    let current = true;
    const capture = analyticsForCurrentSession();
    void desktopSetup()
      .then(async (value) => {
        if (value.preferenceStep === 'complete') return value;
        const completed = await completeDesktopPreferences();
        if (completed.preferenceStep === 'complete' && typeof completed.launchAtLogin === 'boolean')
          capture('login_item_observed', {
            login_item: completed.launchAtLogin ? 'registered' : 'not_registered',
          });
        return completed;
      })
      .then((value) => {
        if (!current) return;
        if (value.preferenceStep !== 'complete') throw new Error(failed.current);
        ready.current();
      })
      .catch((cause) => {
        if (current) setError(errorMessage(cause));
      });
    return () => {
      current = false;
    };
  }, [retry]);

  return (
    <OnboardingFrame step={steps[steps.length - 1] ?? 'brain'} steps={steps}>
      <section className="ob-step">
        <Messages items={[]} typing={!error} />
        {error && (
          <Notice>
            {error}{' '}
            <Button
              variant="ghost"
              onClick={() => {
                setError('');
                setRetry((value) => value + 1);
              }}
            >
              {t('try_again')}
            </Button>
          </Notice>
        )}
      </section>
    </OnboardingFrame>
  );
}
