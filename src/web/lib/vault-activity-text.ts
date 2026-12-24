import type { VaultActivityEntry, VaultActivityReason } from '../../shared/contracts';
import type { TrustBecause } from '../../shared/trust';
import { uiText } from './chat-language';

export function vaultReason(reason: VaultActivityReason) {
  return uiText(`vault.reason.${reason}`);
}

export function becauseText(reason: TrustBecause) {
  if (reason.kind === 'approved') return uiText('vault.because.approved');
  if (reason.kind === 'scheduleApproval') return uiText('vault.because.schedule_approval');
  if (reason.kind === 'message' && reason.whole) return uiText('vault.because.asked');
  return uiText(`vault.because.${reason.kind}`, { quote: `“${reason.text}”` });
}

function formatMoney(amount: { minor: number; currency: string }, locale?: string) {
  const format = new Intl.NumberFormat(locale, { style: 'currency', currency: amount.currency });
  return format.format(amount.minor / 10 ** (format.resolvedOptions().maximumFractionDigits ?? 2));
}

function site(origin: string) {
  try {
    return new URL(origin).host.replace(/^www\./, '');
  } catch {
    return uiText('vault.website');
  }
}

export function vaultActivityTitle(entry: VaultActivityEntry, locale?: string) {
  const host = site(entry.origin);
  const amount = entry.amount ? `${formatMoney(entry.amount, locale)} ` : '';
  const card = entry.itemKind === 'card';
  const say = (key: string) => uiText(`vault.title.${key}`, { site: host, amount });
  switch (entry.action) {
    case 'card':
      return say('card');
    case 'uncertain':
      return say('uncertain');
    case 'permission':
      return say(card ? 'payment_permission' : 'access');
    case 'reveal':
      return say(card ? 'revealed_card' : 'revealed_value');
    case 'session':
      return say('session');
    case 'code':
      return say('code');
    case 'held':
      return say(card ? 'not_paid' : 'not_signed_in');
    case 'asked':
      return say(card ? 'asked_pay' : 'asked_sign_in');
    default:
      return say('login');
  }
}
