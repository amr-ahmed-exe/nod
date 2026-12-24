import type { Connection } from './contracts.ts';

export const onboardingSteps = ['welcome', 'email', 'about', 'brain', 'notifications'] as const;
export const onboardingEmailProviders = ['gmail', 'outlook'] as const;
export const onboardingCalendarProviders = ['googlecalendar', 'outlook'] as const;
export const onboardingVersion = 5;
export type OnboardingStep = (typeof onboardingSteps)[number];

export const profileScopes = [{ id: 'work' }, { id: 'personal' }, { id: 'both' }] as const;
export const profileRoles = [
  { id: 'owner' },
  { id: 'freelance' },
  { id: 'agency' },
  { id: 'engineering' },
  { id: 'product' },
  { id: 'gtm' },
  { id: 'manager' },
  { id: 'student', personal: true },
  { id: 'not_working', personal: true },
] as const;
export const profileWhoFor = [{ id: 'me' }, { id: 'clients' }, { id: 'both' }] as const;
export const profileCompanySizes = [
  { id: 'solo' },
  { id: '2_10' },
  { id: '11_100' },
  { id: '101_1000' },
  { id: '1000_plus' },
] as const;
export const profileJobs = [
  { id: 'email' },
  { id: 'calendar' },
  { id: 'meetings' },
  { id: 'errands' },
  { id: 'research' },
  { id: 'routines' },
] as const;
export const profileTextChars = 200;
export type ProfileScope = (typeof profileScopes)[number]['id'];
export type ProfileRole = (typeof profileRoles)[number]['id'];
export type ProfileWhoFor = (typeof profileWhoFor)[number]['id'];
export type ProfileCompanySize = (typeof profileCompanySizes)[number]['id'];
export type ProfileJob = (typeof profileJobs)[number]['id'];
export const profileBusinessRoles: readonly ProfileRole[] = ['owner', 'freelance', 'agency'];
export type OnboardingProfile = {
  scope?: ProfileScope;
  roles: ProfileRole[];
  roleText?: string;
  whoFor?: ProfileWhoFor;
  companySize?: ProfileCompanySize;
  jobs: ProfileJob[];
  jobsText?: string;
};
export function profileAsksWhoFor(
  scope: ProfileScope | 'skipped' | undefined,
  roles: readonly string[],
) {
  return scope !== 'personal' && profileBusinessRoles.some((role) => roles.includes(role));
}
export function connectedGmail(connection: Connection) {
  return (
    connection.slug === 'gmail' &&
    connection.status === 'connected' &&
    Boolean(connection.connectionId && connection.accountId) &&
    !connection.disconnectPending
  );
}
export function reconnectable(connection: Connection) {
  return (
    Boolean(connection.connectionId && connection.accountId) &&
    !connection.disconnectPending &&
    Boolean(connection.canReconnect) &&
    (connection.status === 'disconnected' || Boolean(connection.reconnectRequired))
  );
}
export type SuggestedTask = {
  id: string;
  title: string;
  source: string;
  kind?: 'now' | 'ongoing';
  daily?: boolean;
  pitch?: string;
  request?: string;
  origin?: 'learned' | 'common' | 'fixed' | 'helper';
};
export type TaskSuggestions = {
  intro: string;
  tasks: SuggestedTask[];
  apps?: string[];
  offer?: boolean;
};
