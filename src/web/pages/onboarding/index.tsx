import { useEffect, useLayoutEffect, useRef, useState, type ComponentType } from 'react';
import type { AccountUser } from '../../../shared/account';
import type { ModelsResponse } from '../../../shared/models';
import {
  onboardingSteps,
  onboardingVersion,
  type OnboardingStep,
} from '../../../shared/onboarding';
import { Button, Notice } from '../../components/ui';
import { SetupProgress } from '../../components/setup-progress';
import {
  desktopRuntimeAvailable,
  desktopRendererReady,
  desktopSettingsAvailable,
  getDesktopSettings,
} from '../../lib/desktop';
import { DesktopPreferencesSetup } from './steps/desktop-preferences';
import { useBrowserTimeZone } from '../../hooks/use-browser-time-zone';
import { modelReady } from '../../hooks/use-models';
import { usePageData } from '../../hooks/use-page-data';
import { api, ApiError, errorMessage } from '../../lib/api';
import { subscribeAppEvents } from '../../lib/app-events';
import { pageDataCache } from '../../lib/page-data-cache';
import { analyticsForCurrentSession, captureAnalytics } from '../../lib/analytics';
import { browserNotificationStatus } from '../../lib/browser-notifications';
import { setChatLanguage } from '../../lib/chat-language';
import { clearStored, readStep, writeStep } from './storage';
import { Welcome } from './steps/welcome';
import { Brain } from './steps/brain';
import { Email } from './steps/email';
import { About } from './steps/about';
import { Notifications } from './steps/notifications';
import { OnboardingFrame } from './frame';
import { useOnboardingText } from './text';

export type StepProps = {
  ownerId: string;
  arrived: 'forward' | 'back';
  quiet?: boolean;
  onNext(): void;
  onBack(): void;
  onSkip?(): void;
  nextLabel?: string;
};

const screens: Record<OnboardingStep, ComponentType<StepProps>> = {
  welcome: Welcome,
  about: About,
  email: Email,
  brain: Brain,
  notifications: Notifications,
};

function notificationsOff(ownerId: string) {
  if (desktopSettingsAvailable()) return true;
  const status = browserNotificationStatus(ownerId);
  return status.available && status.permission !== 'denied' && !status.enabled;
}

function mineEmail() {
  void api('/api/onboarding/suggestions', { method: 'POST', body: '{}' }).catch(() => {});
}

type SetupStep = OnboardingStep | 'preferences';

export function Onboarding({
  user,
  onComplete,
  onFeedback,
}: {
  user: AccountUser;
  onComplete(): Promise<void>;
  onFeedback?(): void;
}) {
  useBrowserTimeZone();
  const t = useOnboardingText();
  const desktop = desktopRuntimeAvailable();
  const models = usePageData<ModelsResponse>('/api/models');
  const [position, setPosition] = useState<{
    step: SetupStep;
    arrived: StepProps['arrived'];
    quiet?: boolean;
  }>(() => {
    const url = new URL(window.location.href);
    const replay = url.searchParams.get('replay') === '1';
    const nativePreferences =
      desktop && url.searchParams.get('preferences') === 'required' && !replay;
    const welcomed = desktop && url.searchParams.get('welcome') === 'complete' && !replay;
    const stored = replay
      ? undefined
      : readStep<{ owner: string; step: string; version?: number }>();
    const savedStep = stored?.step;
    const step: SetupStep = nativePreferences
      ? 'preferences'
      : stored?.owner === user.id &&
          stored.version === onboardingVersion &&
          (onboardingSteps.includes(savedStep as OnboardingStep) ||
            (desktop && savedStep === 'preferences')) &&
          savedStep !== 'welcome'
        ? (savedStep as SetupStep)
        : welcomed
          ? 'email'
          : 'welcome';
    if (step === 'welcome') clearStored();
    return {
      step,
      arrived: 'forward',
      quiet: welcomed && step === 'email',
    };
  });
  const { arrived } = position;
  useEffect(() => {
    const url = new URL(window.location.href);
    const oneTime = ['replay', 'welcome', 'preferences'].filter((name) =>
      url.searchParams.has(name),
    );
    if (!oneTime.length) return;
    for (const name of oneTime) url.searchParams.delete(name);
    window.history.replaceState(null, '', `${url.pathname}${url.search}${url.hash}`);
  }, []);
  const [askNotifications, setAskNotifications] = useState(() => notificationsOff(user.id));
  const step = position.step;
  const index = step === 'preferences' ? onboardingSteps.length : onboardingSteps.indexOf(step);
  const [finishing, setFinishing] = useState(0);
  const [completionFailed, setCompletionFailed] = useState(false);
  const [error, setError] = useState('');
  const [missing, setMissing] = useState<'brain' | 'email' | null>(null);
  const [skipModelStep, setSkipModelStep] = useState<boolean | null>(null);
  const steps = onboardingSteps.filter(
    (item) =>
      (item !== 'brain' || skipModelStep !== true) &&
      (item !== 'notifications' || askNotifications),
  );
  const [mining, setMining] = useState(false);
  const emailSkipped = useRef(false);
  const active = useRef(false);
  const initialModelsChecked = useRef(false);
  const main = useRef<HTMLElement>(null);
  const viewed = useRef<{
    owner: string;
    step: OnboardingStep;
    direction: StepProps['arrived'];
  } | null>(null);

  useEffect(() => {
    desktopRendererReady();
    setChatLanguage(navigator.language?.toLowerCase().startsWith('ar') ? 'ar' : 'en');
  }, []);

  useEffect(() => {
    if (!desktopSettingsAvailable() || position.step === 'preferences') return;
    let current = true;
    void getDesktopSettings()
      .then((settings) => {
        if (current && settings.notifications) setAskNotifications(false);
      })
      .catch(() => {});
    return () => {
      current = false;
    };
  }, [user.id]);

  useEffect(() => {
    if (step === 'notifications' && !askNotifications) next();
  }, [step, askNotifications]);

  useEffect(
    () =>
      subscribeAppEvents(user.id, {
        open: () => pageDataCache.revalidateActive('/api/models'),
        error() {},
        message: (event) => {
          if (JSON.parse(event.data).type === 'refresh')
            pageDataCache.revalidateActive('/api/models');
        },
      }),
    [user.id],
  );

  useEffect(() => {
    writeStep({ owner: user.id, step, version: onboardingVersion });
    if (
      step !== 'preferences' &&
      (viewed.current?.owner !== user.id ||
        viewed.current.step !== step ||
        viewed.current.direction !== arrived)
    ) {
      viewed.current = { owner: user.id, step, direction: arrived };
      captureAnalytics('onboarding_step_viewed', {
        step,
        direction: arrived,
      });
    }
  }, [step, user.id]);

  useLayoutEffect(() => {
    if (main.current) {
      main.current.scrollTop = 0;
      main.current.focus({ preventScroll: true });
    }
  }, [step, user.id]);

  useEffect(() => {
    let current = true;
    void pageDataCache
      .refresh('/api/models')
      .then(() => {
        if (!current) return;
        const latest = pageDataCache.getSnapshot<ModelsResponse>('/api/models');
        const ready = !latest.error && modelReady(latest.data) && !latest.data?.selectionIssue;
        const settled = ready && !latest.data?.selectionChecking;
        initialModelsChecked.current = true;
        setSkipModelStep(settled);
        if (!ready && index > onboardingSteps.indexOf('brain'))
          setPosition({ step: 'brain', arrived: 'forward' });
        if (settled)
          setPosition((position) =>
            position.step === 'brain' ? { step: 'notifications', arrived: 'forward' } : position,
          );
      })
      .catch(() => {
        if (current) setSkipModelStep(false);
      });
    return () => {
      current = false;
    };
  }, [user.id]);

  useEffect(() => {
    if (!initialModelsChecked.current || !models.data) return;
    const ready = modelReady(models.data) && !models.data.selectionIssue;
    const settled = ready && !models.data.selectionChecking;
    setSkipModelStep((previous) =>
      index < onboardingSteps.indexOf('brain') ? settled : previous !== false && ready,
    );
  }, [models.data]);

  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, [user.id]);

  useEffect(() => {
    if (!finishing) return;
    const capture = analyticsForCurrentSession();
    onComplete()
      .then(() => {
        clearStored();
      })
      .catch((cause) => {
        capture('ui_error', { area: 'onboarding', action: 'save' });
        if (active.current) {
          setCompletionFailed(true);
          setError(errorMessage(cause));
          setMissing(
            cause instanceof ApiError && (cause.step === 'brain' || cause.step === 'email')
              ? cause.step
              : null,
          );
        }
      });
  }, [finishing]);

  function retry() {
    setError('');
    setCompletionFailed(false);
    setFinishing((attempt) => attempt + 1);
  }

  function go(offset: 1 | -1) {
    let at = index + offset;
    while (onboardingSteps[at] && !steps.includes(onboardingSteps[at])) at += offset;
    const next = onboardingSteps[at];
    if (next) {
      setError('');
      setCompletionFailed(false);
      setPosition({ step: next, arrived: offset > 0 ? 'forward' : 'back' });
    }
  }

  function skipped() {
    if (step === 'email') emailSkipped.current = true;
    if (step === 'email' || step === 'notifications')
      captureAnalytics('onboarding_step_skipped', { step });
  }

  function next() {
    if (step === 'email') {
      setMining(!emailSkipped.current);
      emailSkipped.current = false;
    }
    if (step === 'about' && mining) mineEmail();
    if (step === 'brain' && mining) mineEmail();
    const following = onboardingSteps.slice(index + 1).some((item) => steps.includes(item));
    if (step !== 'preferences' && following) return void go(1);
    if (desktop && step !== 'preferences')
      return setPosition({ step: 'preferences', arrived: 'forward' });
    if (finishing) return;
    retry();
  }

  if (finishing && !completionFailed) return <SetupProgress title={t('getting_ready')} />;

  if (finishing) {
    return (
      <SetupProgress title={t('finish_failed')} description={t('progress_saved')} error={error}>
        {missing ? (
          <Button
            variant="outline"
            onClick={() => {
              setFinishing(0);
              setCompletionFailed(false);
              setError('');
              setMissing(null);
              setPosition({ step: missing, arrived: 'back' });
            }}
          >
            {t(missing === 'brain' ? 'step.brain' : 'connect_gmail')}
          </Button>
        ) : (
          <Button variant="outline" onClick={retry}>
            {t('try_again')}
          </Button>
        )}
      </SetupProgress>
    );
  }

  if (step === 'preferences') return <DesktopPreferencesSetup onReady={next} steps={steps} />;

  const Screen = screens[step];
  return (
    <OnboardingFrame step={step} steps={steps} onFeedback={onFeedback} mainRef={main}>
      <div className="ob-screen" inert={Boolean(finishing)} aria-busy={Boolean(finishing)}>
        <Screen
          key={step}
          ownerId={user.id}
          arrived={arrived}
          quiet={position.quiet}
          onNext={next}
          onBack={() => void go(-1)}
          onSkip={skipped}
          nextLabel={!desktop && step === steps[steps.length - 1] ? t('start_chatting') : undefined}
        />
      </div>
    </OnboardingFrame>
  );
}
