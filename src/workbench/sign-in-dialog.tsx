/**
 * Signing one provider account in, from wherever the app finds it signed out.
 *
 * The Accounts screen was the only place this could start, so a chat whose
 * login had died said "Internal error: Failed to authenticate" and left the
 * reader to work out that the fix was three screens away. The flow itself —
 * the provider's own program run against the account's own folder, its link
 * and code shown, its answer polled — is the same wherever it starts, so it
 * lives here once and both places draw it (bw-lep5.1).
 *
 * Nothing here ever sees a password or a token of the browser. The provider's
 * own program does the signing in, against its own directory, and this shows
 * the link and the code it printed. An API key the user enters goes to that
 * program too.
 */
'use client';

import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from 'react';

import { Check, LogIn, TriangleAlert } from 'lucide-react';

import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Spinner } from '@/components/ui/spinner';
import { accountLabel } from '@/workbench/account-name';
import { forgetStanding, signedInWords } from '@/workbench/account-standing';
import { inSentence } from '@/workbench/plan-usage';
import type { Provider, ProfileChoice, SignInProgress } from '@/workbench/protocol';
import { useProviderName } from '@/workbench/providers';
import { SignInCodeField, SigningIn, SignInPage } from '@/workbench/sign-in-code-field';
import { sendCommand } from '@/workbench/use-session';

/** How often a running sign-in is asked how it is getting on. */
const POLL_MS = 1500;
/** The same, while the provider verifies what was entered and the user waits. */
const VERIFYING_POLL_MS = 400;

/** The sign-in being watched, if one is. */
interface Signing {
  provider: Provider;
  profile: ProfileChoice;
  progress: SignInProgress;
}

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * One account's sign-in: a way to start it, and the dialog that walks it.
 *
 * `onSettled` is told once each attempt ends, signed in or failed, so the
 * screen underneath can read again what it was showing.
 */
export function useSignIn(onSettled?: (outcome: SignInProgress['state']) => void) {
  const [signing, setSigning] = useState<Signing | null>(null);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  const provider = useProviderName(signing?.provider);
  /** Whether the user said their page handed them a code. */
  const [typing, setTyping] = useState(false);
  /** A code or a choice is on its way to the provider. */
  const [handing, setHanding] = useState(false);
  /** Why it did not get there. */
  const [undelivered, setUndelivered] = useState<string | null>(null);

  /** Start a sign-in and watch it. */
  const start = useCallback(async (provider: Provider, profile: ProfileChoice) => {
    setRefused(null);
    setUndelivered(null);
    setBusy(true);
    try {
      const progress = await sendCommand<SignInProgress>({
        type: 'profile.signin.start',
        provider,
        profileId: profile.id,
      });
      setTyping(false);
      setSigning({ provider, profile, progress });
    } catch (e: unknown) {
      setRefused(said(e));
      // Another try starts in the dialog, which covers the screen under it.
      setUndelivered(said(e));
    } finally {
      setBusy(false);
    }
  }, []);

  // The sign-in happens in a browser tab that is not this one, so there is
  // nothing to wait on here but the answer. Polled rather than streamed: it is
  // one short question, asked while a dialog is open and never otherwise.
  const watching = signing?.progress.state;
  const watchingId = signing?.profile.id;
  const watchingProvider = signing?.provider;
  const done = watching === 'signed-in' || watching === 'failed';
  const verifying = handing || watching === 'verifying';
  const asks = signing?.progress.asks ?? null;
  // With no page to sign in on, what is asked for is the only step.
  const entering = typing || (asks !== null && !signing?.progress.url);
  useEffect(() => {
    // Not while an answer is on its way: what is read then is from before it.
    if (!watchingId || !watchingProvider || done || handing) return;
    let gone = false;
    const timer = setInterval(() => {
      void sendCommand<SignInProgress>({
        type: 'profile.signin.read',
        provider: watchingProvider,
        profileId: watchingId,
      })
        .then((progress) => {
          if (gone) return;
          setSigning((was) => (was && was.profile.id === watchingId ? { ...was, progress } : was));
        })
        .catch(() => {
          // A sign-in the server has forgotten is not an error to shout
          // about; the dialog already shows the last thing it said.
        });
    }, watching === 'verifying' ? VERIFYING_POLL_MS : POLL_MS);
    return () => {
      gone = true;
      clearInterval(timer);
    };
  }, [watchingId, watchingProvider, watching, done, handing]);

  // Once it has ended one way or the other, whatever was drawn from the old
  // login is wrong.
  const settled = useRef(false);
  const told = useRef(onSettled);
  told.current = onSettled;
  useEffect(() => {
    if (!done) {
      settled.current = false;
      return;
    }
    if (settled.current || !watching) return;
    settled.current = true;
    forgetStanding();
    told.current?.(watching);
  }, [done, watching]);

  const close = useCallback(() => {
    if (signing && !done) {
      void sendCommand({
        type: 'profile.signin.cancel',
        provider: signing.provider,
        profileId: signing.profile.id,
      }).catch(() => {});
    }
    setSigning(null);
    setTyping(false);
  }, [signing, done]);

  /** Send the program the line it waits for: a code, or the answer to a choice. */
  const hand = useCallback(async (line: string) => {
    if (!signing) return;
    setHanding(true);
    setUndelivered(null);
    try {
      const progress = await sendCommand<SignInProgress>({
        type: 'profile.signin.paste',
        provider: signing.provider,
        profileId: signing.profile.id,
        code: line,
      });
      setSigning((was) => (was ? { ...was, progress } : was));
    } catch (e: unknown) {
      setUndelivered(said(e));
    } finally {
      setHanding(false);
    }
  }, [signing]);
  // The code was taken once the provider asks something else.
  useEffect(() => {
    if (watching === 'choose') setTyping(false);
  }, [watching]);

  const dialog = (
    <Dialog open={signing !== null} onOpenChange={(open) => !open && close()}>
      <DialogContent data-testid="account-signin-dialog">
        <DialogHeader>
          <DialogTitle>{signing ? `Sign in to ${accountLabel(signing.profile)}` : 'Sign in'}</DialogTitle>
          {/* Said to a screen reader and not drawn: the buttons below are
              the instruction, and a sentence repeating them is reading
              material on a screen that is meant to be used. */}
          <DialogDescription className="sr-only">
            {signing
              ? `You'll sign in with ${provider}.${asks?.secret ? '' : ' Atelier never sees your password.'}`
              : ''}
          </DialogDescription>
        </DialogHeader>
        {signing && (verifying ? typing : typing || !entering) && (
          <SignInSteps progress={signing.progress} verifying={verifying} onChoose={(answer) => void hand(answer)} />
        )}
        {/* A program that can take a code asks for one the moment it starts,
            though most sign-in pages sign the person in by themselves and
            hand nothing back. Drawing a box for a
            code they will never be shown sends them looking for one. So the
            box is behind a sentence, for the flows that do hand one over —
            an SSO sign-in, or a browser on another machine. */}
        {signing?.progress.state === 'paste-the-code' && !entering && !verifying && (
          <Button
            type="button"
            mode="link"
            variant="dim"
            underlined="solid"
            size="sm"
            className="self-start"
            onClick={() => setTyping(true)}
            data-testid="account-signin-has-code"
          >
            {asks ? `Enter the ${inSentence(asks.label)}` : 'Enter a sign-in code'}
          </Button>
        )}
        {signing && !done && entering && (
          <SignInCodeField
            key={asks?.label}
            asks={asks}
            verifying={verifying}
            refused={undelivered ?? signing.progress.refused ?? null}
            onSubmit={(code) => void hand(code)}
          />
        )}
        {verifying && !entering && <SigningIn />}
        {undelivered && !entering && !verifying && (
          <p role="alert" className="break-words text-sm text-danger">
            {undelivered}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" onClick={close} data-testid="account-signin-close">
            {done ? 'Done' : 'Cancel'}
          </Button>
          {/* The program has ended, so another code needs a page of its own. */}
          {signing && watching === 'failed' && (
            <Button disabled={busy} onClick={() => void start(signing.provider, signing.profile)} data-testid="account-signin-again">
              Try again
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );

  return { start, busy, refused, outcome: done ? watching : null, dialog };
}

/** What the sign-in is waiting on, in the words for the step it is at. */
function SignInSteps({
  progress,
  verifying,
  onChoose,
}: {
  progress: SignInProgress;
  verifying: boolean;
  onChoose: (answer: string) => void;
}) {
  if (progress.state === 'signed-in') {
    return (
      <p className="flex items-center gap-2 text-sm text-t-primary" data-testid="account-signin-state">
        <Check className="h-4 w-4 text-success" />
        {signedInWords(progress.standing)}.
      </p>
    );
  }
  if (progress.state === 'failed') {
    const lines = progress.said.split('\n').map((line) => line.trim()).filter(Boolean);
    const reason = lines.at(-1);
    return (
      <div data-testid="account-signin-state">
        <p className="flex items-center gap-2 text-sm text-danger">
          <TriangleAlert className="h-4 w-4" />
          Sign-in failed.
        </p>
        {/* What the program printed, as it printed it, its last line first. It
            is the only party that knows what went wrong, and a wording of our
            own here would be a guess drawn over its answer. */}
        {reason && (
          <p className="mt-1 break-words text-sm text-t-primary" data-testid="account-signin-reason">
            {reason}
          </p>
        )}
        {lines.length > 1 && (
          <pre className="mt-2 max-h-40 overflow-auto whitespace-pre-wrap rounded bg-surface-2 p-2 text-xs text-t-muted">
            {progress.said}
          </pre>
        )}
      </div>
    );
  }
  if (progress.state === 'choose' && progress.choice) {
    return (
      <div role="group" aria-label={progress.choice.question} data-testid="account-signin-state">
        <p className="text-sm text-t-primary">{progress.choice.question}</p>
        <div className="mt-2 flex flex-wrap gap-2">
          {progress.choice.options.map((option) => (
            <Button
              key={option.answer}
              variant="outline"
              size="sm"
              onClick={() => onChoose(option.answer)}
              data-testid="account-signin-choice"
            >
              {option.label}
            </Button>
          ))}
        </div>
      </div>
    );
  }
  if (progress.state === 'downloading' || progress.state === 'starting' || !progress.url) {
    return (
      <p className="flex items-center gap-2 text-sm text-t-muted" data-testid="account-signin-state">
        <Spinner />
        {progress.state === 'downloading' ? progress.said : 'Starting…'}
      </p>
    );
  }
  return (
    <div className="text-sm" data-testid="account-signin-state">
      <SignInPage url={progress.url} />
      {progress.code && (
        <>
          <p className="mb-1 mt-4 text-xs text-t-muted">Verification code</p>
          <p className="font-mono text-lg tracking-wide text-t-primary" data-testid="account-signin-onetime">
            {progress.code}
          </p>
        </>
      )}
      {!verifying && (
        <p className="mt-4 flex items-center gap-2 text-xs text-t-muted">
          <Spinner size="2xs" />
          {progress.code ? 'Waiting for verification…' : 'Waiting for sign-in…'}
        </p>
      )}
    </div>
  );
}

/** A chat's own account, and the sign-in its notice starts. */
export interface ChatAccountSignIn {
  provider: Provider;
  profile: ProfileChoice;
  start: () => void;
  busy: boolean;
  refused: string | null;
  outcome: SignInProgress['state'] | null;
}

/**
 * The account a chat runs on, for a line in its transcript that needs it.
 *
 * Handed down by the chat rather than read by each row: the transcript's rows
 * know what was said, not whose login it was said on. The sign-in itself, and
 * its dialog, belong to the chat and not to the row — the row goes away the
 * moment the account is signed in, and a dialog inside it went with it before
 * it could say so.
 */
export const ChatAccount = createContext<ChatAccountSignIn | null>(null);

/**
 * The sign-in a chat's "Sign in to continue" notice offers, for the account
 * that chat runs on — the same flow the Accounts screen starts.
 */
export function ChatSignIn(): ReactNode {
  const account = useContext(ChatAccount);
  const name = useProviderName(account?.provider);
  if (!account) return null;
  const { profile, start, busy, refused, outcome } = account;
  return (
    <div className="mt-1.5 pb-1 font-sans" data-testid="chat-signin">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-t-primary" data-testid="chat-signin-said">
          {outcome === 'signed-in'
            ? `Signed in to ${accountLabel(profile)}.`
            : `The ${name} account “${accountLabel(profile)}” is signed out. Sign in again to continue.`}
        </span>
        {outcome !== 'signed-in' && (
          <Button
            variant="outline"
            size="sm"
            className="ml-auto"
            disabled={busy}
            onClick={start}
            data-testid="chat-signin-button"
          >
            <LogIn className="mr-1 h-3.5 w-3.5" />
            Sign in to {accountLabel(profile)}
          </Button>
        )}
      </div>
      {refused && (
        <p role="alert" className="mt-1 text-danger" data-testid="chat-signin-refused">
          {refused}
        </p>
      )}
    </div>
  );
}
