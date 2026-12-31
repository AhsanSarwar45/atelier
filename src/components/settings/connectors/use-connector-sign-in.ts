/**
 * One sign-in of a connector: it is started, its page is opened in a new tab,
 * and Atelier is asked every second whether it is done. It is cancelled when
 * the screen that started it goes away.
 */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

import { useSteadyCallback } from '@/hooks/use-steady-callback';
import type { ConnectorCommand, ConnectorSignInStarted, ConnectorSignInStatus } from '@/workbench/connectors';
import { newId } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

export type SignInPhase =
  | { step: 'idle' }
  | { step: 'starting' }
  | { step: 'waiting'; id: string; url: string }
  /** The page was signed in to. What started it is about to close. */
  | { step: 'done' }
  | { step: 'failed'; error: string };

const ASK_EVERY_MS = 1_000;
/** Atelier may be out of reach for a moment while it is asked. After this many times in a row it is an error. */
const ASKS_THAT_MAY_FAIL = 10;

const IDLE: SignInPhase = { step: 'idle' };

function cancel(attempt: string) {
  void sendCommand({ type: 'connectors.sign-in.cancel', attempt }).catch(() => {});
}

/** Opened on the press itself: a tab opened after an answer has come is blocked. */
function blankTab(): Window | null {
  const tab = window.open('about:blank', '_blank');
  if (tab) tab.opener = null;
  return tab;
}

export function useConnectorSignIn(onDone: (id: string) => void) {
  const [phase, setPhase] = useState<SignInPhase>(IDLE);
  const done = useSteadyCallback(onDone);
  /**
   * The name this screen gave to the start that is still open. It is known before
   * the server answers, so a start can be cancelled while it is being made, and
   * cancelling it never ends a later sign-in of the same connector elsewhere.
   */
  const attempt = useRef<string | null>(null);

  const drop = useCallback(() => {
    if (attempt.current) cancel(attempt.current);
    attempt.current = null;
  }, []);
  useEffect(() => drop, [drop]);

  const stop = useCallback(() => {
    drop();
    setPhase(IDLE);
  }, [drop]);

  /** `opensPage` when the sign-in is sure to have a page. */
  const start = useCallback(
    async (command: Extract<ConnectorCommand, { type: 'connectors.connect' | 'connectors.sign-in' }>, opensPage: boolean) => {
      drop();
      const mine = newId();
      attempt.current = mine;
      const tab = opensPage ? blankTab() : null;
      setPhase({ step: 'starting' });
      try {
        const { id, url } = await sendCommand<ConnectorSignInStarted>({ ...command, attempt: mine });
        if (attempt.current !== mine) {
          tab?.close();
          return;
        }
        if (!url) {
          tab?.close();
          attempt.current = null;
          setPhase(IDLE);
          done(id);
          return;
        }
        if (!tab) window.open(url, '_blank', 'noopener');
        else if (!tab.closed) tab.location.replace(url);
        setPhase({ step: 'waiting', id, url });
      } catch (error) {
        tab?.close();
        if (attempt.current !== mine) return;
        attempt.current = null;
        setPhase({ step: 'failed', error: (error as Error).message });
      }
    },
    [drop, done],
  );

  const asked = phase.step === 'waiting' ? phase.id : null;
  useEffect(() => {
    if (!asked) return;
    let timer: ReturnType<typeof setTimeout>;
    let failures = 0;
    let gone = false;
    const settle = (next: SignInPhase) => {
      attempt.current = null;
      setPhase(next);
    };
    const ask = async () => {
      try {
        const status = await sendCommand<ConnectorSignInStatus>({ type: 'connectors.sign-in.status', id: asked });
        if (gone) return;
        failures = 0;
        if (status.state === 'done') {
          settle({ step: 'done' });
          done(status.id ?? asked);
          return;
        }
        if (status.state === 'failed') {
          settle({ step: 'failed', error: status.error ?? 'The sign-in was not completed.' });
          return;
        }
      } catch (error) {
        if (gone) return;
        failures += 1;
        if (failures >= ASKS_THAT_MAY_FAIL) {
          settle({ step: 'failed', error: (error as Error).message });
          return;
        }
      }
      timer = setTimeout(() => void ask(), ASK_EVERY_MS);
    };
    timer = setTimeout(() => void ask(), ASK_EVERY_MS);
    return () => {
      gone = true;
      clearTimeout(timer);
    };
  }, [asked, done]);

  return { phase, start, stop };
}
