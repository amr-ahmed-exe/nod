import type { Configuration } from '../../shared/contracts';
import { Notice } from './ui';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function SetupNotice({ configuration }: { configuration: Configuration }) {
  useInterfaceLanguage();
  if (configuration.integrationsReady) return null;
  return <Notice kind="info">{uiText('chat.app_connections_are_unavailable_try')}</Notice>;
}
