/**
 * Whether each account a picker lists is signed in, and the mark that says so.
 *
 * The Accounts screen was the only place that asked, so a chat could be
 * started on an account whose login had lapsed and fail on its first message.
 * Every list of accounts draws the same mark beside a signed-out one now.
 *
 * Asking costs a process per account on the server, and several pickers can be
 * on screen at once, so one answer per provider is shared and kept for a short
 * while. A finished sign-in forgets it, so the mark goes as soon as it is wrong.
 */
'use client';

import { useEffect, useState } from 'react';

import { TriangleAlert } from 'lucide-react';

import { Tooltip } from '@/components/ui/tooltip';
import { askProvider } from '@/workbench/ask-provider';
import type { Provider, ProfileStanding } from '@/workbench/protocol';

type Standing = Record<string, ProfileStanding>;

/** How long one answer is trusted before it is asked again. */
const KEPT_MS = 30_000;

const asked = new Map<Provider, { at: number; answer: Promise<Standing> }>();
const listeners = new Set<() => void>();

function ask(provider: Provider): Promise<Standing> {
  const cached = asked.get(provider);
  if (cached && Date.now() - cached.at < KEPT_MS) return cached.answer;
  const answer = askProvider<{ standing: Standing }>({ type: 'profiles.standing', provider }).then(
    (r) => r.standing ?? {},
  );
  asked.set(provider, { at: Date.now(), answer });
  // A failed question is not kept, so the next picker asks again.
  answer.catch(() => {
    if (asked.get(provider)?.answer === answer) asked.delete(provider);
  });
  return answer;
}

/** Drop what is known, after a sign-in has changed it, and ask again. */
export function forgetStanding() {
  asked.clear();
  for (const listener of listeners) listener();
}

/**
 * Each of `provider`'s accounts' standing, by profile id. `null` until it is known
 * and when it cannot be read: not knowing is never drawn as signed out.
 */
export function useStanding(provider: Provider | null | undefined, when = true): Standing | null {
  const [standing, setStanding] = useState<{ provider: Provider; standing: Standing } | null>(null);
  const [round, setRound] = useState(0);
  useEffect(() => {
    const listener = () => setRound((n) => n + 1);
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, []);
  useEffect(() => {
    if (!provider || !when) return;
    let live = true;
    ask(provider)
      .then((next) => live && setStanding({ provider, standing: next }))
      .catch(() => live && setStanding(null));
    return () => {
      live = false;
    };
  }, [provider, when, round]);
  return standing && standing.provider === provider ? standing.standing : null;
}

/** Signed out, as the provider said it. A provider that said nothing is not. */
export function signedOut(standing: ProfileStanding | undefined): boolean {
  return Boolean(standing && !standing.signedIn && !standing.unknown);
}

/**
 * How a signed-in account was signed in. Some providers name the account. Others
 * only say what it was signed in with (server/src/workbench/signin.rs).
 */
export function signedInWords(standing: ProfileStanding | null | undefined): string {
  if (standing?.account) return `Signed in as ${standing.account}`;
  return standing?.how ? `Signed in with ${standing.how}` : 'Signed in';
}

/** A warning beside an account's name, said in full on hover. */
export function SignedOutMark({ standing }: { standing: ProfileStanding | undefined }) {
  if (!signedOut(standing)) return null;
  return (
    <Tooltip label="Signed out. Sign in from Settings > Accounts.">
      <span
        className="inline-flex shrink-0 items-center text-warning"
        role="img"
        aria-label="Signed out"
        data-testid="signed-out-mark"
      >
        <TriangleAlert className="h-3.5 w-3.5" aria-hidden="true" />
      </span>
    </Tooltip>
  );
}
