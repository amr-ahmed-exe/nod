import { useState } from 'react';
import { usePageData } from '../hooks/use-page-data';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export function useMemoryDocument(onChange: () => void) {
  useInterfaceLanguage();
  const agents = usePageData<Array<{ id: string; name: string }>>('/api/memory/bots').data ?? [];
  const [chosen, setChosen] = useState('');
  const agent = agents.find(({ id }) => id === chosen);
  return {
    base: agent ? `/api/memory/bots/${agent.id}` : '/api/memory',
    agent,
    picker: (locked: boolean) =>
      agents.length ? (
        <label className="memory-document">
          <span>{uiText('common.memory_of')}</span>
          <select
            className="input"
            value={agent?.id ?? ''}
            disabled={locked}
            onChange={(event) => {
              setChosen(event.target.value);
              onChange();
            }}
          >
            <option value="">{uiText('common.shared')}</option>
            {agents.map(({ id, name }) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </label>
      ) : null,
  };
}
