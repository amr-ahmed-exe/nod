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
  Vault,
} from './common-icons';
import { usePageData } from '../hooks/use-page-data';
import { modelsNeedAttention, type ModelsResponse } from '../../shared/models';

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
  privacy: ShieldCheck,
  usage: Gauge,
  vault: Vault,
};
const summaries: Record<(typeof settingsSections)[number]['id'], string> = {
  general: 'Theme, region, clock and time zone',
  notifications: 'Alerts and quiet hours',
  models: 'Providers and the model Nod uses',
  voice: 'Speech replies and microphone',
  memory: 'Notes Nod keeps about you',
  skills: 'What Nod has learned or added',
  computer: 'Let Nod use this computer',
  privacy: 'Sharing, data and removal',
  usage: 'Spending and request log',
  vault: 'Saved sign-ins and cards',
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
  const models = usePageData<ModelsResponse>('/api/models').data;
  const modelsAttention = !!models && modelsNeedAttention(models.connections);
  const nav = useRef<HTMLElement>(null);
  useEffect(() => {
    nav.current
      ?.querySelector('[aria-current]')
      ?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  }, [active]);
  return (
    <nav ref={nav} className="settings-nav" aria-label="Settings sections">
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
                  <span>{item.label}</span>
                  <span className="settings-nav-summary">{summaries[item.id]}</span>
                </span>
                {item.id === 'models' && modelsAttention && (
                  <span className="settings-nav-attention">
                    <span className="sr-only">Needs attention</span>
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
