import { projectUrl } from '../../../../shared/app-links';
import { ArrowUpRight, Bug } from '../../../components/icons';
import { captureAnalytics } from '../../../lib/analytics';
import type { StepProps } from '..';
import { Bubble, Footer, Messages } from '../motion';

export function Join({ onNext, onBack, nextLabel }: StepProps) {
  return (
    <section className="ob-step ob-join">
      <Messages
        className="ob-join-intro"
        items={[
          <Bubble>
            This Nod is a community fork. Report problems and share ideas on its GitHub page.
          </Bubble>,
        ]}
      />
      <div className="ob-join-community" data-analytics-public>
        <div className="ob-join-links">
          <a
            href={`${projectUrl}/issues`}
            target="_blank"
            rel="noreferrer"
            onClick={() => captureAnalytics('onboarding_community_opened', { channel: 'github' })}
          >
            <Bug size={18} aria-hidden="true" />
            <span>Report problems and share ideas in GitHub issues</span>
            <ArrowUpRight size={16} aria-hidden="true" />
          </a>
        </div>
      </div>
      <Footer onBack={onBack} onNext={onNext} nextLabel={nextLabel ?? 'Continue'} />
    </section>
  );
}
