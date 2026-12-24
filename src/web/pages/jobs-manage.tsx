import { useId, useState } from 'react';
import type { JobCompaniesView, JobPerson } from '../../shared/job-companies';
import { Button, Field, Input, Notice } from '../components/ui';
import { usePageData } from '../hooks/use-page-data';
import { post } from '../lib/api';
import { refusal } from '../lib/refusal';
import { uiText } from '../lib/chat-language';

const everyCompany = '/api/jobs/companies?limit=100000';

export function AddPerson({
  company,
  onAdded,
}: {
  company?: { id: string };
  onAdded(person: JobPerson): void;
}) {
  const [open, setOpen] = useState(false);
  return open ? (
    <AddPersonForm
      company={company}
      onClose={() => setOpen(false)}
      onAdded={(person) => {
        setOpen(false);
        onAdded(person);
      }}
    />
  ) : (
    <div className="jobs-actions">
      <Button size="sm" variant="secondary" onClick={() => setOpen(true)}>
        {uiText('jobs.add_person')}
      </Button>
    </div>
  );
}

function AddPersonForm({
  company,
  onClose,
  onAdded,
}: {
  company?: { id: string };
  onClose(): void;
  onAdded(person: JobPerson): void;
}) {
  const listId = useId();
  const [form, setForm] = useState({ profileUrl: '', company: '', name: '', status: 'invited' });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const known = usePageData<JobCompaniesView>(everyCompany);
  return (
    <form
      className="saved-plan form-stack"
      onSubmit={async (event) => {
        event.preventDefault();
        setBusy(true);
        setError('');
        try {
          const { company: typed, ...person } = form;
          onAdded(
            await post<JobPerson>('/api/jobs/people', {
              ...person,
              ...(company ? { companyId: company.id } : { company: typed }),
            }),
          );
        } catch (cause) {
          setError(refusal(cause));
          setBusy(false);
        }
      }}
    >
      <Field label={uiText('jobs.profile_link')} hint={uiText('jobs.profile_link_hint')}>
        <Input
          autoFocus
          dir="ltr"
          value={form.profileUrl}
          maxLength={300}
          placeholder="https://www.linkedin.com/in/example-name"
          onChange={(event) => setForm({ ...form, profileUrl: event.target.value })}
        />
      </Field>
      <div className="jobs-numbers">
        {!company && (
          <Field label={uiText('jobs.company')}>
            <Input
              dir="auto"
              list={listId}
              value={form.company}
              maxLength={160}
              onChange={(event) => setForm({ ...form, company: event.target.value })}
            />
          </Field>
        )}
        <Field label={uiText('common.name')}>
          <Input
            dir="auto"
            value={form.name}
            maxLength={160}
            onChange={(event) => setForm({ ...form, name: event.target.value })}
          />
        </Field>
        <Field label={uiText('common.status')}>
          <select
            className="input"
            value={form.status}
            onChange={(event) => setForm({ ...form, status: event.target.value })}
          >
            <option value="invited">{uiText('jobs.invited')}</option>
            <option value="accepted">{uiText('jobs.accepted')}</option>
          </select>
        </Field>
      </div>
      <datalist id={listId}>
        {known.data?.companies.map((entry) => (
          <option key={entry.id} value={entry.name} />
        ))}
      </datalist>
      {error && <Notice>{error}</Notice>}
      <div className="jobs-actions">
        <Button
          type="submit"
          size="sm"
          disabled={busy || !form.profileUrl.trim() || !(company || form.company.trim())}
        >
          {busy ? uiText('common.adding') : uiText('common.add')}
        </Button>
        <Button type="button" size="sm" variant="ghost" disabled={busy} onClick={onClose}>
          {uiText('common.cancel')}
        </Button>
      </div>
    </form>
  );
}

export function MergeCompany({
  company,
  busy,
  onMerge,
}: {
  company: { id: string; name: string };
  busy: boolean;
  onMerge(from: string): void;
}) {
  const [open, setOpen] = useState(false);
  return open ? (
    <MergeForm company={company} busy={busy} onMerge={onMerge} onClose={() => setOpen(false)} />
  ) : (
    <Button size="sm" variant="ghost" disabled={busy} onClick={() => setOpen(true)}>
      {uiText('jobs.merge')}
    </Button>
  );
}

function MergeForm({
  company,
  busy,
  onMerge,
  onClose,
}: {
  company: { id: string; name: string };
  busy: boolean;
  onMerge(from: string): void;
  onClose(): void;
}) {
  const [from, setFrom] = useState('');
  const known = usePageData<JobCompaniesView>(everyCompany);
  const others = (known.data?.companies ?? [])
    .filter((entry) => entry.id !== company.id)
    .sort((a, b) => a.name.localeCompare(b.name));
  const other = others.find((entry) => entry.id === from);
  return (
    <div className="form-stack jobs-merge">
      <Field label={uiText('jobs.merge_label')} hint={uiText('jobs.merge_hint')}>
        <select className="input" value={from} onChange={(event) => setFrom(event.target.value)}>
          <option value="">{uiText('jobs.choose_company')}</option>
          {others.map((entry) => (
            <option key={entry.id} value={entry.id}>
              {entry.name}
            </option>
          ))}
        </select>
      </Field>
      <div className="jobs-actions">
        <Button
          size="sm"
          variant="destructive"
          disabled={busy || !other}
          onClick={() => {
            onClose();
            onMerge(from);
          }}
        >
          {other
            ? uiText('jobs.merge_into', { other: other.name, name: company.name })
            : uiText('jobs.merge')}
        </Button>
        <Button size="sm" variant="ghost" disabled={busy} onClick={onClose}>
          {uiText('common.cancel')}
        </Button>
      </div>
    </div>
  );
}
