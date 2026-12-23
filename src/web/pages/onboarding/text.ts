import { chatText, useInterfaceLanguage } from '../../lib/chat-language';

export function useOnboardingText() {
  const language = useInterfaceLanguage();
  return (key: string, values?: Record<string, string | number>) =>
    chatText(language, `onboarding.${key}`, values);
}
