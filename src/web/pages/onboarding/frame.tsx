import type { ReactNode, Ref } from 'react';
import { Bug } from '../../components/icons';
import { onboardingSteps, type OnboardingStep } from '../../../shared/onboarding';
import { NodGlyph } from '../../components/motion';
import { Button } from '../../components/ui';
import { RuntimeProgress } from './runtime-progress';
import { useChatLanguage } from '../../lib/chat-language';
import { useOnboardingText } from './text';

export function OnboardingFrame({
  step,
  steps = onboardingSteps,
  onFeedback,
  mainRef,
  footer,
  children,
}: {
  step: OnboardingStep;
  steps?: readonly OnboardingStep[];
  onFeedback?(): void;
  mainRef?: Ref<HTMLElement>;
  footer?: ReactNode;
  children: ReactNode;
}) {
  const language = useChatLanguage();
  const t = useOnboardingText();
  const welcome = step === 'welcome';
  const progressSteps = steps.filter((item) => item !== 'welcome');
  const index = progressSteps.findIndex((item) => item === step);
  return (
    <div className="ob" data-step={step} dir={language === 'ar' ? 'rtl' : 'ltr'} lang={language}>
      {!welcome && (
        <header className="ob-header">
          <div className="ob-brand">
            <NodGlyph mode="still" />
            <span>Nod</span>
          </div>
          <div
            className="ob-dots"
            role="img"
            aria-label={t('progress', { current: index + 1, total: progressSteps.length })}
          >
            {progressSteps.map((dot, at) => (
              <span
                key={dot}
                data-state={at < index ? 'done' : at === index ? 'current' : 'next'}
              />
            ))}
          </div>
          <div className="ob-header-end">
            {onFeedback && (
              <Button
                id="feedback-launcher"
                variant="ghost"
                size="sm"
                className="ob-feedback"
                onClick={onFeedback}
                aria-label={t('report_bug')}
              >
                <Bug size={16} aria-hidden="true" />
                <span className="ob-header-label">{t('report_bug')}</span>
              </Button>
            )}
          </div>
        </header>
      )}
      {!welcome && <RuntimeProgress />}
      <main className="ob-main" ref={mainRef} tabIndex={-1} aria-label={t(`step.${step}`)}>
        {children}
      </main>
      {footer && <footer className="ob-frame-footer">{footer}</footer>}
    </div>
  );
}
