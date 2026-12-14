import { useContext, useId, useState } from 'react';
import type { Schedule } from '../../shared/contracts';
import { api, errorMessage } from '../lib/api';
import { ChatBots } from '../lib/bots';
import { pageDataCache } from '../lib/page-data-cache';
import { schedulesPath } from '../lib/schedule-reconciliation';
import { SearchPicker } from './search-picker';
import { Notice } from './ui';
import { Checkbox } from './check-controls';

export function ScheduleAgent({ schedule }: { schedule: Schedule }) {
  const bots = useContext(ChatBots);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const id = useId();
  if (!bots.length) return null;
  async function save(botId: string | null, useBotModel: boolean) {
    setBusy(true);
    setError('');
    try {
      const next = await api<Schedule>(`${schedulesPath}/${encodeURIComponent(schedule.id)}/bot`, {
        method: 'PUT',
        body: JSON.stringify({ botId, useBotModel }),
      });
      pageDataCache.update<Schedule[]>(schedulesPath, (current) =>
        (current ?? []).map((item) => (item.id === next.id ? next : item)),
      );
    } catch (cause) {
      setError(errorMessage(cause));
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="work-model schedule-agent">
      <span className="work-model-label" id={`${id}-agent`}>
        Runs as
      </span>
      <SearchPicker
        value={schedule.botId ?? ''}
        onChange={(value) => void save(value || null, false)}
        disabled={busy}
        labelledBy={`${id}-agent`}
        options={[
          { value: '', label: 'No bot' },
          ...bots.map((bot) => ({ value: bot.id, label: bot.name })),
        ]}
        labels={{
          choose: 'Choose the bot this schedule runs as',
          search: 'Search bots',
          placeholder: 'Search bots',
          clear: 'Clear bot search',
          list: 'Bots',
          empty: 'No matching bots',
        }}
      />
      {schedule.botId && !schedule.model && (
        <label className="schedule-agent-model">
          <Checkbox
            checked={schedule.useBotModel === true}
            disabled={busy}
            onCheckedChange={(checked) => void save(schedule.botId ?? null, checked)}
          />
          Use the bot's model
        </label>
      )}
      {error && <Notice>{error}</Notice>}
    </div>
  );
}
