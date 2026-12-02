import type { ExternalSession } from '@/workbench/chat-state';
import type { RestoreRow } from '@/workbench/protocol';

/**
 * Add provider-process facts only to conversations Atelier has never opened.
 *
 * A marker names a provider conversation, not an Atelier session. After an
 * unclean app exit it can outlive the driver which produced it. Copying it
 * onto one of our rows makes a closed chat grow a command timer forever, and
 * talks over an active chat's honest `idle` state after a restart. App rows
 * already get their state from the session store and live stream.
 */
export function withExternalSessions(rows: RestoreRow[], outside: readonly ExternalSession[]): RestoreRow[] {
  const byId = new Map(outside.map((session) => [session.id.toLowerCase(), session]));
  return rows.map((row) => {
    if (row.sessionId !== null || row.externalId === null) {
      return { ...row, runningElsewhere: false, externalSession: null };
    }
    const session = byId.get(row.externalId.toLowerCase()) ?? null;
    return { ...row, runningElsewhere: session !== null, externalSession: session };
  });
}
