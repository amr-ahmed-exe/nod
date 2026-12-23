import { useEffect, useState } from 'react';
import type { JobAutomationView, JobProfileView } from '../../shared/jobs';
import { Button, Field, Input, Loading, Notice } from '../components/ui';
import { Switch } from '../components/check-controls';
import { usePageData } from '../hooks/use-page-data';
import { api, errorMessage } from '../lib/api';
import { formatDateTime, useDateFormat } from '../lib/date-format';
import {
  applyRuleExample,
  automationHeadline,
  limitsChanged,
  parseApplyLimits,
} from '../lib/job-automation';
import { pageDataCache } from '../lib/page-data-cache';
import { uiText, useInterfaceLanguage } from '../lib/chat-language';

export const automationPath = '/api/jobs/automation';

type Message = { kind: 'info' | 'success' | 'error'; text: string } | null;
type Draft = { rules: string; paused: boolean; daily: string; perCompany: string };

const draftOf = (view: JobAutomationView): Draft => ({
  rules: view.rules,
  paused: view.paused,
  daily: String(view.limits.daily),
  perCompany: String(view.limits.perCompany),
});

const send = <T,>(path: string, method: string, body: unknown) =>
  api<T>(path, { method, body: JSON.stringify(body) });

export function Automation({ onSaved }: { onSaved(): void }) {
  useInterfaceLanguage();
  const format = useDateFormat();
  const data = usePageData<JobAutomationView>(automationPath);
  const profile = usePageData<JobProfileView>('/api/jobs/profile');
  const [draft, setDraft] = useState<Draft | null>(null);
  const [dirty, setDirty] = useState(false);
  const [saving, setSaving] = useState(false);
  const [message, setMessage] = useState<Message>(null);
  useEffect(() => {
    if (data.data && !dirty) setDraft(draftOf(data.data));
  }, [data.data, dirty]);
  if (data.error)
    return (
      <Notice>
        {uiText('jobs.apply_load_failed')} {data.error}
      </Notice>
    );
  if (!data.data || !draft || !profile.data)
    return <Loading label={uiText('jobs.apply_loading')} />;
  const view = data.data;
  const edit = (change: Partial<Draft>) => {
    setDraft({ ...draft, ...change });
    setDirty(true);
  };
  const headline = automationHeadline(view);
  const status = view.status;
  const waitingText =
    view.waiting === 0 ? '' : uiText('jobs.waiting_chats', { count: view.waiting });
  const save = async () => {
    const limits = parseApplyLimits(draft);
    if (!limits.ok) {
      setMessage({ kind: 'error', text: limits.error });
      return;
    }
    setSaving(true);
    setMessage(null);
    try {
      const patch: Record<string, unknown> = {};
      if (draft.rules !== view.rules) patch.rules = draft.rules;
      if (draft.paused !== view.paused) patch.proactivePaused = draft.paused;
      if (Object.keys(patch).length) {
        await send('/api/preferences', 'PATCH', patch);
        void pageDataCache.refresh('/api/preferences', true);
      }
      if (limitsChanged(view, draft)) {
        await send('/api/jobs/profile', 'PUT', {
          profile: { ...profile.data!.profile, applyLimits: limits.value },
          revision: profile.data!.revision,
        });
      }
      setDirty(false);
      setMessage({ kind: 'success', text: uiText('jobs.apply_saved') });
      await Promise.all([data.refresh(), profile.refresh()]);
      onSaved();
    } catch (cause) {
      setMessage({ kind: 'error', text: errorMessage(cause) });
      void Promise.all([data.refresh(), profile.refresh()]);
    } finally {
      setSaving(false);
    }
  };
  return (
    <form
      className="jobs-panel form-stack"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <p className="muted">{uiText('jobs.apply_intro')}</p>
      <Notice kind={headline.kind}>{headline.text}</Notice>
      {status && (
        <p className="jobs-meta" data-testid="auto-apply-status">
          {uiText('jobs.last_check')} {status.state}
          {status.reason ? `. ${status.reason}` : ''}
          {status.at ? ` (${formatDateTime(status.at, format)})` : ''}
        </p>
      )}
      <Field label={uiText('jobs.your_rules')} hint={uiText('jobs.rules_hint')}>
        <textarea
          className="input jobs-list-input"
          dir="auto"
          maxLength={8000}
          value={draft.rules}
          onChange={(event) => edit({ rules: event.target.value })}
        />
      </Field>
      {!view.coveredBy && !draft.rules.includes(applyRuleExample) && (
        <div className="jobs-actions">
          <Button
            type="button"
            size="sm"
            variant="secondary"
            onClick={() =>
              edit({
                rules: draft.rules.trim()
                  ? `${draft.rules.trim()}\n${applyRuleExample}`
                  : applyRuleExample,
              })
            }
          >
            {uiText('jobs.add_rule')}
          </Button>
        </div>
      )}
      <div className="jobs-switch-row">
        <span id="jobs-automation-preparation">{uiText('jobs.preparation')}</span>
        <Switch
          checked={!draft.paused}
          aria-labelledby="jobs-automation-preparation"
          disabled={saving}
          onCheckedChange={(enabled) => edit({ paused: !enabled })}
        />
      </div>
      <p className="field-hint">{uiText('jobs.preparation_hint')}</p>
      <div className="jobs-numbers">
        <Field label={uiText('jobs.chats_a_day')} hint={uiText('jobs.zero_off')}>
          <Input
            type="number"
            min={0}
            max={20}
            value={draft.daily}
            onChange={(event) => edit({ daily: event.target.value })}
          />
        </Field>
        <Field label={uiText('jobs.per_company_limit')}>
          <Input
            type="number"
            min={1}
            max={10}
            value={draft.perCompany}
            onChange={(event) => edit({ perCompany: event.target.value })}
          />
        </Field>
      </div>
      <p className="field-hint">
        {uiText('jobs.changes_note')} {waitingText}
      </p>
      {message && <Notice kind={message.kind}>{message.text}</Notice>}
      <div className="jobs-actions">
        <Button type="submit" size="sm" disabled={saving || !dirty}>
          {saving ? uiText('common.saving') : uiText('common.save_2')}
        </Button>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          disabled={!dirty}
          onClick={() => {
            setDraft(draftOf(view));
            setDirty(false);
            setMessage(null);
          }}
        >
          {uiText('jobs.undo_changes')}
        </Button>
      </div>
    </form>
  );
}
