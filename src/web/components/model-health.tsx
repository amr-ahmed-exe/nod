import { useEffect, useRef, useState } from 'react';
import {
  describeModelHealth,
  modelHealthKey,
  type ModelHealth as Health,
} from '../../shared/model-health';
import {
  modelProviderNames,
  type ModelChoice,
  type ModelLoad,
  type ModelSelection,
} from '../../shared/models';
import { useModels } from '../hooks/use-models';
import { Button } from './ui';
import { modelOf } from './model-targets';
import { LoaderCircle, RefreshCw } from './icons';
import './model-health.css';

const clock = (iso: string) =>
  new Date(iso).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });

function loadLabel(load: ModelLoad | undefined) {
  if (!load || load.state === 'unknown') return '';
  if (load.state === 'full') return 'At capacity';
  const percent = load.percent === null ? '' : ` ${Math.round(load.percent)} %`;
  return load.state === 'busy' ? `Busy${percent}` : `Idle${percent}`;
}

function sightLabel(choice: ModelChoice | undefined, tried: boolean | undefined) {
  const sees = choice?.vision ?? tried;
  if (sees === undefined) return 'Images not checked yet';
  if (!sees) return 'Text only';
  return choice?.vision === undefined ? 'Reads images (tested)' : 'Reads images';
}

export function ModelHealthSection() {
  const models = useModels();
  const [checking, setChecking] = useState('');
  const data = models.data;
  const refresh = useRef(models.refresh);
  refresh.current = models.refresh;
  useEffect(() => {
    const timer = setInterval(() => void refresh.current(), 60000);
    return () => clearInterval(timer);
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
    <section className="model-health" aria-label="Model health">
      <div className="model-section-heading">
        <h3>Model health</h3>
      </div>
      <ul className="model-health-list">
        {rows.map((row, index) => {
          const key = modelHealthKey(row.connectionId, row.modelId);
          const choice = modelOf(data, row);
          const connection = data.connections.find((item) => item.id === row.connectionId);
          const health: Health | undefined = data.health?.[key];
          const state = describeModelHealth(health, clock);
          const load = loadLabel(data.load?.[key]);
          const failed = data.checked?.key === key ? data.checked.error : null;
          return (
            <li className="model-health-row" key={key} data-tone={state.tone}>
              <div className="model-health-identity">
                <strong>{choice?.name ?? row.modelId}</strong>
                <span>
                  {index === 0 ? 'Chat model' : `Backup ${index}`}
                  {connection ? ` · ${modelProviderNames[connection.provider]}` : ''}
                </span>
                <span>
                  {sightLabel(choice, data.sight?.[key]?.sees)}
                  {load && ` · ${load}`}
                </span>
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
              <Button
                type="button"
                variant="ghost"
                size="sm"
                disabled={models.busy || Boolean(checking)}
                aria-label={`Check ${choice?.name ?? row.modelId} now`}
                onClick={() => void check(row)}
              >
                {checking === key ? (
                  <LoaderCircle size={14} aria-hidden="true" />
                ) : (
                  <RefreshCw size={14} aria-hidden="true" />
                )}
                {checking === key ? 'Checking…' : 'Check now'}
              </Button>
            </li>
          );
        })}
      </ul>
      {rows.length === 1 && (
        <p className="model-health-note">
          No backup model is chosen, so if this one is at capacity Nod can’t move to another. Add
          one above.
        </p>
      )}
      <p className="model-health-note">Check now sends one tiny request, and a tiny test picture when Nod doesn’t know yet if the model reads pictures. It only runs when you click it.</p>
    </section>
  );
}
