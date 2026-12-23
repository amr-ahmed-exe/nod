import { useSyncExternalStore } from 'react';
import {
  chatTablesLoaded,
  currentChatLanguage,
  currentInterfaceLanguage,
  interfaceChoice,
  subscribeLanguage,
  type ChatLanguage,
  type InterfaceChoice,
} from './language-store';

export * from './language-store';

export function useChatLanguage(): ChatLanguage {
  useSyncExternalStore(
    subscribeLanguage,
    () => `${currentChatLanguage()}:${chatTablesLoaded()}`,
    () => 'en:false',
  );
  return currentChatLanguage();
}

export function useInterfaceLanguage(): ChatLanguage {
  useSyncExternalStore(
    subscribeLanguage,
    () => `${currentInterfaceLanguage()}:${chatTablesLoaded()}`,
    () => 'en:false',
  );
  return currentInterfaceLanguage();
}

export function useInterfaceChoice(): InterfaceChoice {
  return useSyncExternalStore(subscribeLanguage, interfaceChoice, () => 'system');
}
