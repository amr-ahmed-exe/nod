import { formatTime } from '../lib/date-format';
import { useEffect, useRef, useState } from 'react';
import { modelHealthKey, type ModelHealth as Health } from '../../shared/model-health';
import { describeModelHealth, describeModelHealthRule } from '../lib/model-health-text';
import {
  modelProviderNames,
  type ModelChoice,
  type ModelSelection,
  type ModelSight,
} from '../../shared/models';
import { useModels } from '../hooks/use-models';
import { Button } from './ui';
import { modelOf } from './model-targets';
import { LoaderCircle, RefreshCw } from './icons';
import './model-health.css';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

const clock = (iso: string) => formatTime(iso);

function sightLabel(choice: ModelChoice | undefined, sight: ModelSight | undefined) {
  const sees = choice?.vision ?? sight?.sees;
  if (sees === undefined) return uiText('models.images');
  if (!sees) return uiText('common.text_4');
  return choice?.vision === undefined && sight?.how !== 'listed'
    ? uiText('models.reads')
    : uiText('common.reads');
}

export function ModelHealthSection() {
  useInterfaceLanguage();
  const models = useModels();
  const [checking, setChecking] = useState('');
  const data = models.data;
  const refresh = useRef(models.refresh);
  refresh.current = models.refresh;
  useEffect(() => {
    const soon = setTimeout(() => void refresh.current(), 3000);
    const timer = setInterval(() => void refresh.current(), 15000);
    return () => {
      clearTimeout(soon);
      clearInterval(timer);
    };
  }, []);
  if (!data?.selection) return null;
  const rows: ModelSelection[] = [data.selection];
  for (const backup of data.backups ?? [])
    if (
      !rows.some(
        (row) => row.connectionId === backup.connectionId && row.modelId === backup.modelId,
      )
    )
      rows.push(backup);
  async function check(row: ModelSelection) {
    const key = modelHealthKey(row.connectionId, row.modelId);
    setChecking(key);
    await models.change('/api/models/health', 'POST', {
      connectionId: row.connectionId,
      modelId: row.modelId,
    });
    setChecking('');
  }
  return (
    <section className="model-health" aria-label={uiText('common.model_4')}>
      <div className="model-section-heading">
        <h3>{uiText('common.model_4')}</h3>
      </div>
      <ul className="model-health-list">
        {rows.map((row, index) => {
          const key = modelHealthKey(row.connectionId, row.modelId);
          const choice = modelOf(data, row);
          const connection = data.connections.find((item) => item.id === row.connectionId);
          const health: Health | undefined = data.health?.[key];
          const state = describeModelHealth(health, clock);
          const failed = data.checked?.key === key ? data.checked.error : null;
          return (
            <li className="model-health-row" key={key} data-tone={state.tone}>
              <div className="model-health-identity">
                <strong>{choice?.name ?? row.modelId}</strong>
                <span>
                  {index === 0 ? uiText('common.chat_2') : uiText('common.backup', { index })}
                  {connection ? ` · ${modelProviderNames[connection.provider]}` : ''}
                </span>
                <span>{sightLabel(choice, data.sight?.[key])}</span>
              </div>
              <div className="model-health-state">
                <span className="model-health-label" role="status">
                  <i aria-hidden="true" />
                  {state.label}
                </span>
                {(state.detail || failed) && (
                  <span className="model-health-detail" data-analytics-private dir="auto">
                    {failed ?? state.detail}
                  </span>
                )}
              </div>
              {connection?.provider !== 'opencode-cli' && (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={models.busy || Boolean(checking)}
                  aria-label={uiText('models.check', { modelId: choice?.name ?? row.modelId })}
                  onClick={() => void check(row)}
                >
                  {checking === key ? (
                    <LoaderCircle size={14} aria-hidden="true" />
                  ) : (
                    <RefreshCw size={14} aria-hidden="true" />
                  )}
                  {checking === key ? uiText('common.checking_2') : uiText('common.check_4')}
                </Button>
              )}
            </li>
          );
        })}
      </ul>
      {rows.length === 1 && <p className="model-health-note">{uiText('models.no_6')}</p>}
      <p className="model-health-note">{describeModelHealthRule(data.healthRule)}</p>
      <p className="model-health-note">{uiText('models.check_2')}</p>
    </section>
  );
}
