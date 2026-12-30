/**
 * One sign-in of a connector: it is started, its page is opened in a new tab,
 * and Atelier is asked every second whether it is done. It is cancelled when
 * the screen that started it goes away.
 */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

import { useSteadyCallback } from '@/hooks/use-steady-callback';
import type { ConnectorCommand, ConnectorSignInStarted, ConnectorSignInStatus } from '@/workbench/connectors';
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

function cancel(id: string) {
  void sendCommand({ type: 'connectors.sign-in.cancel', id }).catch(() => {});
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
  /** Which start is the current one. An answer to an earlier one is dropped. */
  const attempt = useRef(0);
  const waiting = useRef<string | null>(null);

  const drop = useCallback(() => {
    attempt.current += 1;
    if (waiting.current) cancel(waiting.current);
    waiting.current = null;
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
      const mine = attempt.current;
      const tab = opensPage ? blankTab() : null;
      setPhase({ step: 'starting' });
      try {
        const { id, url } = await sendCommand<ConnectorSignInStarted>(command);
        if (attempt.current !== mine) {
          tab?.close();
          if (url) cancel(id);
          return;
        }
        if (!url) {
          tab?.close();
          setPhase(IDLE);
          done(id);
          return;
        }
        waiting.current = id;
        if (!tab) window.open(url, '_blank', 'noopener');
        else if (!tab.closed) tab.location.replace(url);
        setPhase({ step: 'waiting', id, url });
      } catch (error) {
        tab?.close();
        if (attempt.current === mine) setPhase({ step: 'failed', error: (error as Error).message });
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
      waiting.current = null;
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
