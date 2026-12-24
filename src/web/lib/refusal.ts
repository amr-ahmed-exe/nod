import { ApiError, errorMessage } from './api';
import { uiText } from './chat-language';

export type Refusal = { code?: string | null; message: string; values?: Record<string, string> };

const texts: Record<string, string> = {
  job_gone: 'jobs.refused_gone',
  job_apply_chat_open: 'jobs.refused_apply_open',
  job_not_profile_link: 'jobs.refused_profile_link',
  job_company_needed: 'jobs.refused_company_needed',
  job_person_known: 'jobs.refused_person_known',
  job_company_gone: 'jobs.refused_company_gone',
  job_company_name: 'jobs.refused_company_name',
  job_merge_same: 'jobs.refused_merge_same',
  job_merge_apply_chat: 'jobs.refused_merge_apply',
  job_no_such_name: 'jobs.refused_no_such_name',
  job_closed: 'jobs.refused_closed',
  job_wrong_posting: 'jobs.refused_wrong_posting',
  job_company_changed: 'jobs.refused_company_changed',
  job_person_changed: 'jobs.refused_person_changed',
  job_person_gone: 'jobs.refused_person_gone',
  backup_busy: 'backup.reason_busy',
  backup_missing: 'backup.reason_missing',
  backup_incomplete: 'backup.reason_incomplete',
  backup_interrupted: 'backup.reason_interrupted',
  backup_damaged: 'backup.reason_damaged',
  backup_space: 'backup.reason_space',
  backup_partial: 'backup.reason_partial',
  backup_database: 'backup.reason_database',
  backup_files: 'backup.reason_files',
  backup_load: 'backup.reason_load',
  backup_start: 'backup.reason_start',
};

const leads = ['unchanged', 'uncopied', 'unopened'];
const isolated = (value: string) => `\u2068${value}\u2069`;

export function refusalText({ code, message, values = {} }: Refusal) {
  const key = code ? texts[code] : undefined;
  const before = leads
    .filter((name) => values[name])
    .map((name) => uiText(`backup.reason_${name}`));
  if (!key && !before.length) return message;
  const shown = Object.fromEntries(
    Object.entries(values).map(([name, value]) => [
      name,
      isolated(name === 'status' ? uiText(`jobs.${value}`) : value),
    ]),
  );
  return [...before, key && uiText(key, shown), values.cause && isolated(values.cause)]
    .filter(Boolean)
    .join(' ');
}

export function refusal(cause: unknown) {
  return cause instanceof ApiError ? refusalText(cause) : errorMessage(cause);
}
