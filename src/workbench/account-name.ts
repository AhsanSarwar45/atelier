import type { ProfileChoice } from '@/workbench/protocol';

/**
 * The name an account is shown under. A renamed system account keeps the
 * `(System)` marker so it is still recognisable as the boot-time account.
 */
export function accountLabel(profile: Pick<ProfileChoice, 'name' | 'system'>): string {
  if (!profile.system || profile.name === 'System') return profile.name;
  return /\(System\)$/i.test(profile.name) ? profile.name : `${profile.name} (System)`;
}
