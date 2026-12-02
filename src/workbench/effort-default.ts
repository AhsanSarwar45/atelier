/**
 * Why an effort cannot be starred as the account's default, or null when it can.
 *
 * Claude keeps Max and Ultracode for one session: Max is refused as a saved
 * `effortLevel`, and Ultracode is a session switch rather than a level at all.
 * The server refuses both too; this is the reason the picker shows instead.
 */
export function whyEffortCannotBeDefault(provider: string, effort: string): string | null {
  if (provider !== 'claude') return null;
  if (effort === 'max') return 'Claude supports Max for the current session only; it cannot be saved as the system default';
  if (effort === 'ultracode') return 'Claude supports Ultracode for the current session only; it cannot be saved as the system default';
  return null;
}
