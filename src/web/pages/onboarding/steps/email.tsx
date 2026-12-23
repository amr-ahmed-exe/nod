import { onboardingEmailProviders } from '../../../../shared/onboarding';
import type { StepProps } from '..';
import { useOnboardingText } from '../text';
import { PersonalConnection } from './personal-connection';

export function Email(props: StepProps) {
  const t = useOnboardingText();
  return (
    <PersonalConnection
      {...props}
      kind="email"
      providerSlugs={onboardingEmailProviders}
      introduction={t('email.introduction')}
      action={t('email.action')}
      note={t('email.note')}
    />
  );
}
