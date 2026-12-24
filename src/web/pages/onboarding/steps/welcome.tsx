import { useEffect, type CSSProperties } from 'react';
import { LockKeyhole, MousePointerClick, ShieldCheck, Sparkles } from '../../../components/icons';
import { NodGlyph } from '../../../components/motion';
import { Button } from '../../../components/ui';
import { projectUrl } from '../../../../shared/app-links';
import { uiText } from '../../../lib/chat-language';
import { desktopRuntimeAvailable } from '../../../lib/desktop';
import type { StepProps } from '..';
import { useOnboardingText } from '../text';

function differentiators(t: ReturnType<typeof useOnboardingText>, local: boolean) {
  return [
    {
      icon: MousePointerClick,
      title: t('welcome.tasks_title'),
      text: t('welcome.tasks_text'),
    },
    {
      icon: Sparkles,
      title: t('welcome.proactive_title'),
      text: t('welcome.proactive_text', {
        page: `${uiText('common.settings')} > ${uiText('section.notifications')}`,
      }),
    },
    {
      icon: LockKeyhole,
      title: t(local ? 'welcome.local_title' : 'welcome.server_title'),
      text: t('welcome.private_text'),
    },
    {
      icon: ShieldCheck,
      title: t('welcome.control_title'),
      text: t('welcome.control_text'),
    },
  ];
}

export function Welcome({
  onNext,
  actionLabel,
  local = desktopRuntimeAvailable() ||
    ['localhost', '127.0.0.1', '[::1]'].includes(location.hostname),
  note = true,
}: Omit<StepProps, 'ownerId'> & { actionLabel?: string; local?: boolean; note?: boolean }) {
  const t = useOnboardingText();
  useEffect(() => {
    const press = (event: KeyboardEvent) => {
      const surface =
        event.target === document.body || event.target === document.querySelector('.ob-main');
      if (event.key !== 'Enter' || !surface || event.repeat) return;
      onNext();
    };
    window.addEventListener('keydown', press);
    return () => window.removeEventListener('keydown', press);
  }, [onNext]);

  return (
    <section className="ob-step ob-welcome">
      <div className="ob-welcome-content">
        <h1 className="ob-welcome-wordmark" aria-label="Nod">
          <NodGlyph size={48} mode="bounce" className="ob-welcome-mark" />
          <span aria-hidden="true">Nod</span>
        </h1>
        <p className="ob-welcome-copy">{t('welcome.copy')}</p>
        <ul className="ob-welcome-points">
          {differentiators(t, local).map(({ icon: Icon, title, text }, index) => (
            <li
              key={title}
              className="ob-welcome-point"
              style={{ '--point-delay': `${200 + index * 90}ms` } as CSSProperties}
            >
              <span className="ob-welcome-point-icon" aria-hidden="true">
                <Icon size={18} />
              </span>
              <span>
                <strong>{title}</strong>
                <span>{text}</span>
              </span>
            </li>
          ))}
        </ul>
        <Button onClick={onNext}>{actionLabel ?? t('welcome.start')}</Button>
      </div>
      {note && <WelcomeNote />}
    </section>
  );
}

export function WelcomeNote() {
  const t = useOnboardingText();
  return (
    <p className="ob-welcome-note">
      {t('welcome.fork')}
      <br />
      <a className="ob-link" href={projectUrl} target="_blank" rel="noreferrer">
        {t('welcome.source')}
      </a>
    </p>
  );
}
