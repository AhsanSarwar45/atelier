/**
 * The connectors of one chat, in its details: the ones it has, with what is
 * wrong with them, then the ones it does not have and why. A row opens the
 * connector in Settings.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import Link from 'next/link';

import { Check, CircleUser, Clock, Folder, PowerOff, Replace, type LucideIcon } from 'lucide-react';

import { ConnectorIcon, SignInAgain, canSignIn } from '@/components/settings/connectors/parts';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { Badge } from '@/components/ui/badge';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { connectorHref, type ChatConnector, type ChatConnectors as Listed, type ConnectorAccount } from '@/workbench/connectors';
import { SYSTEM_PROFILE, type SessionState } from '@/workbench/protocol';
import { isMidTurn, sendCommand } from '@/workbench/use-session';

/** How often the list is read again while a connector waits for the turn to end. */
const WAITING_MS = 3000;

const REASON: Record<ChatConnector['reasons'][number]['kind'], LucideIcon> = { account: CircleUser, project: Folder, replaced: Replace, off: PowerOff };

/** The account's own tab in Settings, where a server of its own is switched and signed in to. */
function accountHref({ provider, profileId }: ConnectorAccount): string {
  const to = new URLSearchParams({ section: provider, tab: 'connectors' });
  if (profileId !== SYSTEM_PROFILE) to.set('account', profileId);
  return `/settings?${to}`;
}

interface ChatConnectorsProps {
  sessionId: string;
  /** Whether the panel this is in is open. */
  shown: boolean;
  /** What the chat is doing. Its agent takes up a change between turns, and when it starts. */
  state?: SessionState;
  account?: ConnectorAccount;
}

/** Reads nothing until its panel has been open once. */
export function ChatConnectors(props: ChatConnectorsProps) {
  const [seen, setSeen] = useState(props.shown);
  if (props.shown && !seen) setSeen(true);
  return seen ? <Connectors {...props} /> : null;
}

function Connectors({ sessionId, shown, state, account }: ChatConnectorsProps) {
  const [listed, setListed] = useState<{ of: string; answer: Listed } | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const { list, error } = useConnectors();
  const again = useCallback(() => setAttempt((n) => n + 1), []);
  const { signIn, dialog } = useSignInAgain(list?.services ?? [], again);
  const running = state && (isMidTurn(state) ? 'turn' : state === 'dormant' || state === 'starting' ? state : 'open');

  // Read after the list of them all, and again with each new one: a connector was changed, here or in Settings.
  const ready = list !== null || error !== null;
  useEffect(() => {
    if (!shown || !ready) return;
    let live = true;
    sendCommand<Listed>({ type: 'connectors.chat', sessionId })
      .then((answer) => {
        if (!live) return;
        setListed({ of: sessionId, answer });
        setUnread(null);
      })
      .catch((e: unknown) => live && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [sessionId, shown, running, account?.provider, account?.profileId, attempt, list, ready]);

  const now = listed?.of === sessionId ? listed.answer : null;
  const waiting = shown && now !== null && now.has.some((c) => c.pending);
  useEffect(() => {
    if (!waiting) return;
    const timer = setInterval(again, WAITING_MS);
    return () => clearInterval(timer);
  }, [waiting, again]);

  if (!now) return unread !== null ? <ReadFailed what="Couldn’t load the connectors." why={unread} onRetry={again} /> : <Spinner label="Loading…" size="sm" />;

  const row = (c: ChatConnector, has: boolean) => {
    const connector = list?.connectors.find((one) => one.id === c.id);
    const href = c.id !== null ? connectorHref(c.id) : account && accountHref(account);
    return (
      <ChatRow
        // A server of the account's own has no id, and its name is the one it is listed under.
        key={c.id ?? `own ${c.name}`}
        connector={c}
        has={has}
        href={href}
        onSignIn={connector && canSignIn(connector) ? () => signIn(connector) : undefined}
      />
    );
  };

  return (
    <div className="flex min-w-0 flex-col gap-1.5" data-testid="chat-connectors">
      {now.has.length > 0 ? (
        <Panel asChild inset="none" className="divide-y divide-border/40 overflow-hidden">
          <ul>{now.has.map((c) => row(c, true))}</ul>
        </Panel>
      ) : (
        <p className="text-xs text-t-muted">No connectors</p>
      )}
      {now.hasNot.length > 0 && (
        <>
          <h4 className="pt-1.5 text-xs text-t-muted">Not in this chat</h4>
          <Panel asChild inset="none" className="divide-y divide-border/40 overflow-hidden">
            <ul data-testid="chat-connectors-not">{now.hasNot.map((c) => row(c, false))}</ul>
          </Panel>
        </>
      )}
      {dialog}
    </div>
  );
}

function ChatRow({ connector, has, href, onSignIn }: { connector: ChatConnector; has: boolean; href?: string; onSignIn?: () => void }) {
  const { id, name, icon, state, pending, reasons } = connector;
  const expired = has && state === 'signedOut';
  return (
    <li className="relative flex min-h-11 items-center gap-2.5 px-2.5 py-2 transition-colors has-[>a:hover]:bg-accent/40" data-testid={`chat-connector-${id ?? name}`}>
      {href && (
        // Laid over the whole row, under the button it can hold.
        <Link href={href} aria-label={`Open ${name}`} className="absolute inset-0 outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring" />
      )}
      <ConnectorIcon icon={icon} className={has ? 'size-7' : 'size-7 opacity-60'} />
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-2 gap-y-1.5">
        <div className="min-w-0 flex-1 basis-24">
          <p className="truncate text-sm text-t-primary" title={name}>
            {name}
          </p>
          {expired && <p className="text-xs text-warning">Not signed in</p>}
          {has && state === 'failed' && <p className="text-xs text-danger">Not working</p>}
        </div>
        {pending && (
          <Badge variant="secondary" size="sm" className="shrink-0">
            <Clock aria-hidden="true" /> After this turn
          </Badge>
        )}
        {expired && onSignIn && <SignInAgain name={name} onClick={onSignIn} />}
        {reasons.length > 0 && (
          <div className="flex w-full flex-wrap gap-1.5">
            {reasons.map(({ kind, text }) => {
              const Icon = REASON[kind];
              return (
                <Badge key={`${kind} ${text}`} variant="secondary" size="sm" className="max-w-full font-normal">
                  <Icon aria-hidden="true" />
                  <span className="truncate">{text}</span>
                </Badge>
              );
            })}
          </div>
        )}
      </div>
      {has && state === 'connected' && !pending && <Check role="img" aria-label="Connected" className="size-4 shrink-0 text-t-secondary" />}
    </li>
  );
}
