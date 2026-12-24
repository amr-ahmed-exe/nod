import { useEffect, useRef, type MouseEvent } from 'react';
import { settingsSections } from '../lib/settings-sections';
import type { AccountTab } from './account-menu';
import {
  Bell,
  Brain,
  ChevronRight,
  Gauge,
  KeyRound,
  ListChecks,
  Mic,
  Monitor,
  Settings,
  ShieldCheck,
  Smartphone,
  Vault,
} from './common-icons';
import { usePageData } from '../hooks/use-page-data';
import { modelsNeedAttention, type ModelsResponse } from '../../shared/models';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const plain = (event: MouseEvent) =>
  !(event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0);

const sectionIcons = {
  general: Settings,
  notifications: Bell,
  models: KeyRound,
  voice: Mic,
  memory: Brain,
  skills: ListChecks,
  computer: Monitor,
  devices: Smartphone,
  privacy: ShieldCheck,
  usage: Gauge,
  vault: Vault,
};
const summaries: Record<(typeof settingsSections)[number]['id'], () => string> = {
  general: () => uiText('phone.summary_general'),
  notifications: () => uiText('phone.summary_notifications'),
  models: () => uiText('phone.summary_models'),
  voice: () => uiText('phone.summary_voice'),
  memory: () => uiText('phone.summary_memory'),
  skills: () => uiText('phone.summary_skills'),
  computer: () => uiText('phone.summary_computer'),
  devices: () => uiText('phone.summary_devices'),
  privacy: () => uiText('phone.summary_privacy'),
  usage: () => uiText('phone.summary_usage'),
  vault: () => uiText('phone.summary_vault'),
};
const sections = settingsSections.map((item) => ({ ...item, icon: sectionIcons[item.id] }));
const groups = [
  sections.filter((item) => item.id !== 'usage' && item.id !== 'vault'),
  sections.filter((item) => item.id === 'usage' || item.id === 'vault'),
];

export function SettingsNav({
  active,
  onSection,
}: {
  active: string;
  onSection(tab: AccountTab, trigger: HTMLElement): void;
}) {
  useInterfaceLanguage();
  const models = usePageData<ModelsResponse>('/api/models').data;
  const modelsAttention = !!models && modelsNeedAttention(models.connections);
  const nav = useRef<HTMLElement>(null);
  useEffect(() => {
    nav.current
      ?.querySelector('[aria-current]')
      ?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  }, [active, modelsAttention]);
  return (
    <nav ref={nav} className="settings-nav" aria-label={uiText('common.settings_3')}>
      {groups.map((group, index) => (
        <ul key={index} className={index ? 'settings-nav-ruled' : undefined}>
          {group.map((item) => (
            <li key={item.id}>
              <a
                href={item.path}
                className="settings-nav-item"
                aria-current={active === item.id ? 'true' : undefined}
                onClick={(event) => {
                  if (!plain(event)) return;
                  event.preventDefault();
                  onSection(item.label, event.currentTarget);
                }}
              >
                <item.icon size={16} aria-hidden="true" />
                <span className="settings-nav-text">
                  <span>{item.title()}</span>
                  <span className="settings-nav-summary">{summaries[item.id]()}</span>
                </span>
                {item.id === 'models' && modelsAttention && (
                  <span className="settings-nav-attention">
                    <span className="sr-only">{uiText('common.needs')}</span>
                  </span>
                )}
                <ChevronRight size={16} className="settings-nav-chevron" aria-hidden="true" />
              </a>
            </li>
          ))}
        </ul>
      ))}
    </nav>
  );
}
