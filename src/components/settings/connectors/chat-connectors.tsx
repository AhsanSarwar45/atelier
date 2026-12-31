/**
 * The connectors of one chat, in its details: the ones it has, with what is
 * wrong with them, the account's own servers that nobody signed in to, folded
 * away, then the ones it does not have and why. A row opens the connector in
 * Settings.
 */
'use client';

import { useCallback, useEffect, useState, type ReactNode } from 'react';

import Link from 'next/link';

import { Check, CircleUser, Clock, Folder, PowerOff, Replace, type LucideIcon } from 'lucide-react';

import { ConnectorIcon, SignInAgain, canSignIn } from '@/components/settings/connectors/parts';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { connectorHref, type ChatConnector, type ChatConnectors as Listed, type ConnectorAccount } from '@/workbench/connectors';
import { SYSTEM_PROFILE, type SessionState } from '@/workbench/protocol';
import { isMidTurn, sendCommand } from '@/workbench/use-session';

/** How often the list is read again while a connector waits for the turn to end. */
const WAITING_MS = 3000;

const REASON: Record<ChatConnector['reasons'][number]['kind'], LucideIcon> = { account: CircleUser, project: Folder, replaced: Replace, off: PowerOff };

/** The page of a server of the account's own, on the account's tab in Settings. */
function serverHref({ provider, profileId }: ConnectorAccount, server: string): string {
  const to = new URLSearchParams({ section: provider, tab: 'connectors', item: server });
  if (profileId !== SYSTEM_PROFILE) to.set('account', profileId);
  return `/settings?${to}`;
}

/** The page of a server of the project, or of one kept out of it. */
function projectServerHref(projectId: string, { provider, profileId }: ConnectorAccount, server: string): string {
  return `/project?${new URLSearchParams({ id: projectId, settings: 'connectors', pitem: `${provider}/${server} ${profileId}` })}`;
}

interface ChatConnectorsProps {
  sessionId: string;
  projectId: string | null;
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

function Connectors({ sessionId, projectId, shown, state, account }: ChatConnectorsProps) {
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

  const hrefOf = ({ id, server, ofProject }: ChatConnector) => {
    if (id !== null) return connectorHref(id);
    if (!account || server === null) return undefined;
    if (!ofProject) return serverHref(account, server);
    return projectId === null ? undefined : projectServerHref(projectId, account, server);
  };
  const row = (c: ChatConnector, at: number, has: boolean) => {
    const connector = list?.connectors.find((one) => one.id === c.id);
    return (
      <ChatRow
        // A server that is not Atelier's has no such id, and two can have one name.
        key={c.id ?? `own ${at}`}
        connector={c}
        has={has}
        href={hrefOf(c)}
        onSignIn={connector && canSignIn(connector) ? () => signIn(connector) : undefined}
      />
    );
  };

  // A plugin can bring many servers, and one without a sign-in has no tools.
  const isUnsigned = (c: ChatConnector) => c.id === null && c.state === 'signedOut';
  const usable = now.has.filter((c) => !isUnsigned(c));
  const unsigned = now.has.filter(isUnsigned);

  return (
    <div className="flex min-w-0 flex-col gap-1.5" data-testid="chat-connectors">
      {usable.length > 0 ? <Rows>{usable.map((c, at) => row(c, at, true))}</Rows> : <p className="text-xs text-t-muted">No connectors</p>}
      {unsigned.length > 0 && (
        <Collapsible>
          <CollapsibleTriggerRow size="sm" className="w-full py-1.5 max-md:min-h-11">
            Not signed in
            <span className="text-t-muted">{unsigned.length}</span>
          </CollapsibleTriggerRow>
          <CollapsibleContent>
            <Rows data-testid="chat-connectors-unsigned">{unsigned.map((c, at) => row(c, at, false))}</Rows>
          </CollapsibleContent>
        </Collapsible>
      )}
      {now.hasNot.length > 0 && (
        <>
          <h4 className="pt-1.5 text-xs text-t-muted">Not in this chat</h4>
          <Rows data-testid="chat-connectors-not">{now.hasNot.map((c, at) => row(c, at, false))}</Rows>
        </>
      )}
      {dialog}
    </div>
  );
}

function Rows(props: { children: ReactNode; 'data-testid'?: string }) {
  return (
    <Panel asChild inset="none" className="divide-y divide-border/40 overflow-hidden">
      <ul {...props} />
    </Panel>
  );
}

const LINE = 'flex min-w-0 items-center gap-1 text-xs text-t-muted';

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
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm text-t-primary" title={name}>
          {name}
        </p>
        {expired && <p className="text-xs text-warning">Not signed in</p>}
        {has && state === 'failed' && <p className="text-xs text-danger">Not working</p>}
        {pending && (
          <p className={LINE}>
            <Clock className="size-3 shrink-0" aria-hidden="true" /> After this turn
          </p>
        )}
        {reasons.map(({ kind, text }) => {
          const Icon = REASON[kind];
          return (
            <p key={`${kind} ${text}`} className={LINE} title={text}>
              <Icon className="size-3 shrink-0" aria-hidden="true" />
              <span className="truncate">{text}</span>
            </p>
          );
        })}
      </div>
      {expired && onSignIn && <SignInAgain name={name} onClick={onSignIn} short />}
      {has && state === 'connected' && !pending && <Check role="img" aria-label="Connected" className="size-4 shrink-0 text-t-secondary" />}
    </li>
  );
}
