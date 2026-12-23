import { chatText, useChatLanguage } from '../../lib/chat-language';

export function useOnboardingText() {
  const language = useChatLanguage();
  return (key: string, values?: Record<string, string | number>) =>
    chatText(language, `onboarding.${key}`, values);
}
