import { useState } from 'react';
import type { Connection } from '../../shared/contracts';
import { integrationServices } from '../../shared/integrations';
import { usePageData } from '../hooks/use-page-data';
import { ServiceLogo } from './service-logo';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

type Idea = { title: string; when: string; app?: string };

const ideas: Idea[] = [
  {
    get title() {
      return uiText('ideas.plan_week');
    },
    get when() {
      return uiText('ideas.fridays');
    },
  },
  {
    get title() {
      return uiText('ideas.recap_week');
    },
    get when() {
      return uiText('ideas.fridays');
    },
  },
  {
    get title() {
      return uiText('ideas.news_brief');
    },
    get when() {
      return uiText('common.weekdays');
    },
  },
  {
    get title() {
      return uiText('ideas.watch_price');
    },
    get when() {
      return uiText('common.every_2');
    },
  },
  {
    get title() {
      return uiText('ideas.invoices');
    },
    get when() {
      return uiText('common.every');
    },
  },
  {
    get title() {
      return uiText('ideas.competitors');
    },
    get when() {
      return uiText('common.every_3');
    },
  },
  {
    get title() {
      return uiText('ideas.brief_day');
    },
    get when() {
      return uiText('ideas.weekday_mornings');
    },
    app: 'googlecalendar',
  },
  {
    get title() {
      return uiText('ideas.brief_tomorrow');
    },
    get when() {
      return uiText('ideas.every_evening');
    },
    app: 'googlecalendar',
  },
  {
    get title() {
      return uiText('ideas.week_free_time');
    },
    get when() {
      return uiText('ideas.mondays');
    },
    app: 'googlecalendar',
  },
  {
    get title() {
      return uiText('ideas.next_meeting');
    },
    get when() {
      return uiText('ideas.every_hour');
    },
    app: 'googlecalendar',
  },
  {
    get title() {
      return uiText('ideas.emails_reply');
    },
    get when() {
      return uiText('common.weekdays');
    },
    app: 'gmail',
  },
  {
    get title() {
      return uiText('ideas.summarize_email');
    },
    get when() {
      return uiText('ideas.every_evening');
    },
    app: 'gmail',
  },
  {
    get title() {
      return uiText('ideas.slack_threads');
    },
    get when() {
      return uiText('ideas.every_evening');
    },
    app: 'slack',
  },
  {
    get title() {
      return uiText('ideas.notion_open');
    },
    get when() {
      return uiText('ideas.fridays');
    },
    app: 'notion',
  },
  {
    get title() {
      return uiText('ideas.linear_moved');
    },
    get when() {
      return uiText('common.weekdays');
    },
    app: 'linear',
  },
  {
    get title() {
      return uiText('ideas.outlook_reply');
    },
    get when() {
      return uiText('common.weekdays');
    },
    app: 'outlook',
  },
];
const invitations = ['googlecalendar', 'gmail', 'slack', 'notion', 'linear'];

function shuffled<T>(items: T[]) {
  const list = [...items];
  for (let index = list.length - 1; index > 0; index--) {
    const other = Math.floor(Math.random() * (index + 1));
    [list[index], list[other]] = [list[other]!, list[index]!];
  }
  return list;
}

export function ScheduleIdeas({ first, onAsk }: { first: boolean; onAsk(text: string): void }) {
  useInterfaceLanguage();
  const { data: connections } = usePageData<Connection[]>('/api/apps');
  const { data: personal, loading } = usePageData<{ ideas: Idea[] }>('/api/schedules/ideas');
  const [order] = useState(() => shuffled(ideas));
  const connected = new Set(
    (connections ?? []).filter((item) => item.status === 'connected').map((item) => item.slug),
  );
  const missing = connections && invitations.find((app) => !connected.has(app));
  const invite = missing ? order.find((idea) => idea.app === missing) : undefined;
  const mined = (personal?.ideas ?? [])
    .filter(
      (idea) =>
        (!idea.app || connected.has(idea.app)) &&
        idea.title.toLowerCase() !== invite?.title.toLowerCase(),
    )
    .slice(0, 2);
  const titles = new Set(mined.map((idea) => idea.title.toLowerCase()));
  const fixed = order.filter((idea) => !titles.has(idea.title.toLowerCase()));
  const shown = [
    ...mined,
    ...fixed
      .filter((idea) => !idea.app || connected.has(idea.app))
      .sort((a, b) => Number(Boolean(b.app)) - Number(Boolean(a.app)))
      .slice(0, (invite ? 2 : 3) - mined.length),
    ...(invite ? [invite] : []),
  ];
  if (loading && !personal) return null;
  return (
    <section className="schedule-ideas" aria-labelledby="schedule-ideas-title">
      <h2 id="schedule-ideas-title">
        {first ? uiText('ideas.or_start') : uiText('ideas.more_ideas')}
      </h2>
      <div className="task-cards">
        {shown.map((idea) => {
          const app = idea.app && !connected.has(idea.app) ? idea.app : undefined;
          const name = app ? (integrationServices[app]?.name ?? app) : '';
          return (
            <button
              key={idea.title}
              type="button"
              className="task-card"
              onClick={() =>
                onAsk(
                  uiText('ideas.ask_idea', {
                    value1: app
                      ? uiText('ideas.connect_and_schedule', { name })
                      : uiText('ideas.schedule_this'),
                    title: idea.title,
                    value3: idea.when.toLowerCase(),
                  }),
                )
              }
            >
              <span className="task-title">{idea.title}</span>
              <span className="task-meta">
                {idea.app && <ServiceLogo slug={idea.app} size={16} />}
                <span>
                  {app ? uiText('ideas.when_connect', { when: idea.when, name }) : idea.when}
                </span>
              </span>
            </button>
          );
        })}
      </div>
    </section>
  );
}
