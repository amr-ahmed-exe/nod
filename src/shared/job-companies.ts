import type { JobPeopleLink, JobPosting } from './job-postings';

export const jobPersonStatuses = [
  'invited',
  'accepted',
  'asked',
  'replied',
  'referred',
  'declined',
] as const;
export type JobPersonStatus = (typeof jobPersonStatuses)[number];

const jobStatusOrder: JobPersonStatus[] = [
  'invited',
  'accepted',
  'asked',
  'replied',
  'declined',
  'referred',
];
export const laterStatuses = (status: JobPersonStatus) =>
  jobStatusOrder.slice(jobStatusOrder.indexOf(status) + 1);

export const jobCompanyFilters = [
  'all',
  'waiting',
  'to_ask',
  'asked',
  'replied',
  'next_wave',
  'no_luck',
] as const;
export type JobCompanyFilter = (typeof jobCompanyFilters)[number];

export const jobNoLuckChoices = ['auto', 'no_luck', 'keep_trying'] as const;
export type JobNoLuckChoice = (typeof jobNoLuckChoices)[number];

export type JobCompanyCounts = {
  invited: number;
  accepted: number;
  asked: number;
  replied: number;
  referred: number;
};

export type JobNoLuck = {
  value: boolean;
  by: 'owner' | 'rule' | 'helper' | null;
  since: string | null;
  choice: JobNoLuckChoice;
};

export const jobOutcomeLabels = ['interview', 'rejection', 'other'] as const;
export type JobOutcomeLabel = (typeof jobOutcomeLabels)[number];
export type JobOutcome = { label: JobOutcomeLabel; at: string };

export const jobFollowUpStates = ['waiting', 'due', 'done', 'dismissed'] as const;
export type JobFollowUp = { state: (typeof jobFollowUpStates)[number]; at: string };

export const jobWaveStates = ['open', 'waiting', 'next', 'stopped', 'done'] as const;
export type JobWaveState = (typeof jobWaveStates)[number];

export type JobWaves = {
  state: JobWaveState;
  wave: number;
  inWave: number;
  left: number;
  more: number;
  invited: number;
  size: number;
  max: number;
  today: number;
  week: number;
  daily: number;
  weekly: number;
  over: 'day' | 'week' | null;
  until: string | null;
  owed: number;
};

export type JobLimits = {
  noAcceptDays: number;
  noReplyDays: number;
  waves: { size: number; max: number };
  apply: { daily: number; perCompany: number };
};

export const jobDraftStates = [
  'filled',
  'tailoring',
  'tailored',
  'failed',
  'edited',
  'missing',
] as const;
export type JobDraftState = (typeof jobDraftStates)[number];

export type JobOpeningChoice =
  { postingId: string } | { programme: string; track?: string } | { position: string };

export type JobOpening = {
  by: 'owner' | 'guess';
  name: string;
  choice: JobOpeningChoice;
  url: string | null;
  closed: boolean;
  score: number | null;
  quick: boolean;
};

export type JobOpeningOption = {
  choice: JobOpeningChoice;
  name: string;
  score: number | null;
  quick: boolean;
};

export type JobDraft = {
  text: string;
  raw: string;
  state: JobDraftState;
  reason: string;
  note: string;
  early: boolean;
  language: string;
  languageBy: 'owner' | 'guess' | 'default' | null;
  templateRevision: number | null;
  missing: string[];
  editedBy: 'owner' | 'nod' | null;
  at: string | null;
  otherPosition: boolean;
};

export type JobCompany = {
  id: string;
  name: string;
  aliases: string[];
  linkedinUrl: string | null;
  peopleLink: JobPeopleLink;
  careersUrl: string | null;
  openPostings: number;
  bestScore: number | null;
  counts: JobCompanyCounts;
  noLuck: JobNoLuck;
  applyChat: {
    id: string;
    state: 'open' | 'starting' | 'lost';
    progress: 'working' | 'needs_you' | 'done' | null;
    by: 'owner' | 'rule' | null;
  } | null;
  waves: JobWaves;
  revision: number;
  lastActivityAt: string | null;
  outcome: JobOutcome | null;
  followUps: number;
};

export type JobCompaniesView = {
  companies: JobCompany[];
  total: number;
  counts: Record<JobCompanyFilter, number>;
  limits: JobLimits;
  invites: { today: number; week: number; daily: number; weekly: number };
};

export type JobPerson = {
  id: string;
  companyId: string;
  name: string;
  headline: string;
  language: string;
  profileKey: string;
  profileUrl: string;
  messageUrl: string | null;
  status: JobPersonStatus;
  statusAt: string | null;
  times: Partial<Record<JobPersonStatus, string>>;
  opening: JobOpening | null;
  draft: string;
  draftRevision: number;
  draftInfo: JobDraft | null;
  revision: number;
  updatedAt: string;
  followUp: JobFollowUp | null;
};

export type JobCompanyView = JobCompany & {
  opening: JobOpening | null;
  openings: JobOpeningOption[];
  people: JobPerson[];
  postings: JobPosting[];
  limits: JobLimits;
};

export type JobNoLuckResult = {
  company: JobCompanyView;
  apply:
    | null
    | { state: 'started' | 'reused' | 'resumed' | 'needs_you' }
    | { state: 'failed'; error: string };
};
