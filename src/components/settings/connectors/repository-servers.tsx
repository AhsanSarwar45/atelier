/**
 * The MCP servers of a project that are not connectors: the ones its own files
 * define, for the provider that reads the file, and the ones an account has
 * that its provider keeps out of this project. Each account signs in to a
 * server of the repository for itself.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { GitBranch, LogIn, LogOut } from 'lucide-react';

import { Tile } from '@/components/settings/connectors/choice-card';
import { AccountChip, AccountName, ConnectorIcon, OpenRow, RowSwitch, useAccountName } from '@/components/settings/connectors/parts';
import { counted } from '@/components/settings/connectors/reach';
import { ItemDialog, useOpenItem } from '@/components/settings/item-page';
import { AUTH, McpPage } from '@/components/settings/mcp-page';
import { NOT_SWITCHABLE } from '@/components/settings/mcp-servers-panel';
import { SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { useToast } from '@/hooks/use-toast';
import { cn } from '@/lib/utils';
import type { RepositoryServer, RepositoryServerAccount } from '@/workbench/connectors';
import { useMcpSignIn } from '@/workbench/mcp-sign-in';
import type { McpSignInStarted, Provider } from '@/workbench/protocol';
import { changes, onChange } from '@/workbench/synced';
import { sendCommand } from '@/workbench/use-session';

const itemOf = (s: RepositoryServer) => `${s.provider}/${s.id}`;
/** One of an account's own is a row for each account. */
const keyOf = (s: RepositoryServer) => [itemOf(s), s.source, ...(s.ofAccount ? s.accounts.map((a) => a.profileId) : [])].join(' ');
/** The server an address names. A chat's link has the account but not where the server is from. */
function openedOf(servers: RepositoryServer[], opened: string): RepositoryServer | undefined {
  const [item] = opened.split(' ');
  return (
    servers.find((s) => keyOf(s) === opened) ??
    servers.find((s) => s.accounts.some((a) => `${itemOf(s)} ${a.profileId}` === opened)) ??
    servers.find((s) => itemOf(s) === item && !s.ofAccount) ??
    servers.find((s) => itemOf(s) === opened)
  );
}
const lacksSignIn = (a: RepositoryServerAccount) => a.auth !== null && a.auth !== 'signedIn' && a.actions.includes('signIn');
const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The one server a chat shows, and the chat's account. */
export interface OnlyServer {
  provider: Provider;
  id: string;
  profileId?: string;
}

/** The project's list, and the switches of the rows as they were just set. */
function useServers(projectId: string) {
  const [listed, setListed] = useState<RepositoryServer[] | null>(null);
  /** The ones of an account that were let in here. The list has only those kept out, and the row stays to be switched back. */
  const [letIn, setLetIn] = useState<RepositoryServer[]>([]);
  const [unread, setUnread] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const again = useCallback(() => setAttempt((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    sendCommand<{ servers: RepositoryServer[] }>({ type: 'connectors.repository', projectId })
      .then((answer) => {
        if (!live) return;
        setListed(answer.servers);
        setUnread(null);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
  }, [projectId, attempt]);
  // A sign-in ends in the browser, and the files change in an editor.
  useEffect(() => {
    const stop = onChange(changes.connectors, again);
    window.addEventListener('focus', again);
    return () => {
      stop();
      window.removeEventListener('focus', again);
    };
  }, [again]);

  const draw = (server: RepositoryServer, on: boolean, replacedBy: RepositoryServer['replacedBy'] = null) => {
    const key = keyOf(server);
    const now = { ...server, on, replacedBy };
    if (server.ofAccount) setLetIn((was) => [...was.filter((s) => keyOf(s) !== key), ...(on ? [now] : [])]);
    setListed((was) => {
      if (!was) return was;
      if (was.some((s) => keyOf(s) === key)) return was.map((s) => (keyOf(s) === key ? { ...s, on, replacedBy } : s));
      // One that was let in is in the list again only when it is next read.
      return on ? was : [...was, now];
    });
  };
  const kept = letIn.filter((s) => !listed?.some((other) => keyOf(other) === keyOf(s)));
  return { servers: listed && [...listed, ...kept], unread, again, draw };
}

export function RepositoryServers({
  projectId,
  place,
  folder,
  item,
  onItem,
  only,
}: {
  projectId: string;
  /** The project's name. */
  place: string;
  folder: string;
  /** The server whose page is open: `provider/id`, then a space and an account when it is one account's. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  only?: OnlyServer;
}) {
  const { servers, unread, again, draw } = useServers(projectId);
  const [opened, setOpened] = useOpenItem(item, onItem);
  const [busy, setBusy] = useState<string | null>(null);
  const nameOf = useAccountName();
  const { toast } = useToast();
  const signIn = useMcpSignIn(() => {
    toast({ title: 'Signed in' });
    again();
  });

  if (!servers) {
    if (unread !== null) return <ReadFailed what="Couldn’t load the repository’s servers." why={unread} onRetry={again} />;
    return only ? <Spinner label="Loading…" size="sm" /> : null;
  }

  const act = async (server: RepositoryServer, failed: string, run: () => Promise<void>) => {
    setBusy(keyOf(server));
    try {
      await run();
    } catch (e) {
      toast({ title: `Couldn’t ${failed}. Try again.`, description: said(e), variant: 'destructive' });
    } finally {
      setBusy(null);
    }
  };
  const whereOf = (server: RepositoryServer, account: RepositoryServerAccount) => ({ provider: server.provider, scope: 'project', projectPath: folder, profileId: account.profileId }) as const;

  const change = (server: RepositoryServer, on: boolean) => {
    const { provider, source, id } = server;
    draw(server, on);
    return act(server, 'change the server', async () => {
      try {
        if (server.ofAccount) await sendCommand({ type: 'mcp.set-enabled', ...whereOf(server, server.accounts[0]!), source, id, enabled: on });
        else await sendCommand({ type: 'connectors.repository.switch', projectId, provider, source, id, on });
      } catch (e) {
        draw(server, !on, server.replacedBy);
        throw e;
      }
    });
  };
  const signInTo = (server: RepositoryServer, account: RepositoryServerAccount) =>
    act(server, 'sign in', async () => {
      const started: McpSignInStarted = await signIn.start(whereOf(server, account), server);
      // Its dialog has the page's link and takes the code.
      if (started.asksForCode) return;
      if (started.url) window.open(started.url, '_blank', 'noopener');
      toast({ title: 'Sign-in opened in the browser' });
      again();
    });
  const signOutOf = (server: RepositoryServer, account: RepositoryServerAccount) =>
    act(server, 'sign out', async () => {
      await sendCommand({ type: 'mcp.logout', ...whereOf(server, account), id: server.id });
      toast({ title: 'Signed out' });
      again();
    });

  /** The accounts that are asked about: in a chat, its own alone. */
  const readers = (s: RepositoryServer) => (only?.profileId === undefined ? s.accounts : s.accounts.filter((a) => a.profileId === only.profileId));
  const isOnly = (s: RepositoryServer) => !only || (s.provider === only.provider && s.id === only.id && (!s.ofAccount || only.profileId === undefined || readers(s).length > 0));

  /** What the line under the name says after the file. */
  const stateOf = (s: RepositoryServer): { text: string; warns?: boolean } | null => {
    if (s.replacedBy) return { text: `Replaced by ${s.replacedBy.name}` };
    const without = readers(s).filter(lacksSignIn);
    if (!s.on || without.length === 0) return null;
    if (without.length === readers(s).filter((a) => a.auth !== null).length) return { text: 'Not signed in', warns: true };
    const [first] = without;
    return { text: `Not signed in on ${without.length === 1 ? nameOf({ ...first!, provider: s.provider }) : counted(without.length, 'account')}`, warns: true };
  };

  const toggle = (s: RepositoryServer, testId: string) => (
    <RowSwitch
      label={s.ofAccount ? `${s.name} in ${place} on ${nameOf({ ...s.accounts[0]!, provider: s.provider })}` : `${s.name} in ${place}`}
      checked={s.on}
      disabled={busy !== null}
      why={s.switchable || s.ofAccount ? undefined : NOT_SWITCHABLE}
      onChange={(on) => void change(s, on)}
      testId={`${testId}-${s.id}`}
    />
  );

  const row = (s: RepositoryServer) => {
    const state = stateOf(s);
    const without = readers(s).filter(lacksSignIn);
    // By itself on a phone, a server shows the one thing it needs.
    const asks = s.on && without.length > 0;
    return (
      <OpenRow key={keyOf(s)} label={`Open ${s.name}`} onOpen={() => setOpened(s.ofAccount ? keyOf(s) : itemOf(s))} data-testid={`repository-server-${s.id}`}>
        {s.icon ? <ConnectorIcon icon={s.icon} /> : s.ofAccount ? <ConnectorIcon icon={null} /> : <Tile icon={GitBranch} />}
        <div className="flex min-w-0 flex-1 items-center gap-4">
          <div className="min-w-0 flex-1 row-wide:w-64 row-wide:flex-none">
            <p className="truncate text-sm font-medium text-t-primary">{s.name}</p>
            <p className="truncate text-xs text-t-muted">
              {s.file}
              {state && (
                <span className={cn(only && asks && 'max-md:hidden')}>
                  {' · '}
                  <span className={cn(state.warns && 'text-warning')} data-testid={`repository-state-${s.id}`}>
                    {state.text}
                  </span>
                </span>
              )}
            </p>
          </div>
          <div className="hidden min-w-0 flex-wrap items-center gap-1.5 row-wide:flex">
            {/* Every account of the provider reads the file. */}
            <AccountChip account={s.ofAccount ? { ...s.accounts[0]!, provider: s.provider } : { provider: s.provider, profileId: '', name: null }} />
          </div>
        </div>
        {busy === keyOf(s) && <Spinner size="2xs" className="text-t-muted" />}
        {asks && (
          <Button
            variant="outline"
            size="sm"
            className={cn('relative', !only && 'max-md:hidden')}
            disabled={busy !== null}
            aria-label={`Sign in to ${s.name}`}
            // With several accounts, its page says which.
            onClick={() => (without.length === 1 ? void signInTo(s, without[0]!) : setOpened(itemOf(s)))}
            data-testid={`repository-login-${s.id}`}
          >
            <LogIn /> Sign in
          </Button>
        )}
        <div className={cn('contents', only && asks && 'max-md:hidden')}>{toggle(s, 'repository-switch')}</div>
      </OpenRow>
    );
  };

  const shown = servers.filter(isOnly);
  const open = opened === null ? undefined : openedOf(servers, opened);
  const dialogs = (
    <>
      <ItemDialog open={!!open} onClose={() => setOpened(null)} title={open?.name ?? 'MCP server'} testId="repository-dialog">
        {open && (
          <McpPage
            info={{
              name: open.id,
              title: open.name,
              icon: open.icon ?? undefined,
              transport: open.transport,
              runs: open.command ? [open.command, ...open.args].join(' ') : open.url ?? undefined,
              from: open.file,
              standing: open.replacedBy ? { label: 'Not in chats', value: `Chats use ${open.replacedBy.name}` } : undefined,
            }}
            actions={toggle(open, 'repository-page-switch')}
          >
            <SignIns server={open} disabled={busy !== null} onSignIn={(account) => void signInTo(open, account)} onSignOut={(account) => void signOutOf(open, account)} />
          </McpPage>
        )}
      </ItemDialog>
      {signIn.dialog}
    </>
  );

  if (only) {
    return (
      <>
        {shown.length > 0 ? <SettingsGroup className="mb-0">{shown.map(row)}</SettingsGroup> : <p className="text-sm text-t-tertiary">Not found</p>}
        {dialogs}
      </>
    );
  }
  const inFiles = shown.filter((s) => !s.ofAccount);
  const keptOut = shown.filter((s) => s.ofAccount);
  return (
    <>
      {inFiles.length > 0 && (
        <SettingsGroup title="From the repository" data-testid="repository-servers">
          {inFiles.map(row)}
        </SettingsGroup>
      )}
      {keptOut.length > 0 && (
        <SettingsGroup title="Off in this project" data-testid="project-off-servers">
          {keptOut.map(row)}
        </SettingsGroup>
      )}
      {dialogs}
    </>
  );
}

/** Every account of the provider, with its own sign-in to the server. */
function SignIns({ server, disabled, onSignIn, onSignOut }: { server: RepositoryServer; disabled: boolean; onSignIn: (account: RepositoryServerAccount) => void; onSignOut: (account: RepositoryServerAccount) => void }) {
  const nameOf = useAccountName();
  const accounts = server.accounts.filter((a) => a.auth !== null || a.actions.length > 0);
  if (accounts.length === 0) return null;
  return (
    <ul className="divide-y divide-border/40 rounded-md border border-border/60" aria-label="Accounts" data-testid="repository-accounts">
      {accounts.map((a) => {
        const account = { ...a, provider: server.provider };
        return (
          <li key={a.profileId} className="flex min-h-14 items-center gap-3 px-3 py-2">
            <AccountName account={account} className="flex-1 text-sm text-t-secondary" />
            {a.auth && <span className={cn('shrink-0 text-xs', lacksSignIn(a) && server.on ? 'text-warning' : 'text-t-muted')}>{AUTH[a.auth]}</span>}
            {server.on && a.actions.includes('signIn') && (
              <Button variant="outline" size="sm" disabled={disabled} aria-label={`Sign in to ${server.name} on ${nameOf(account)}`} onClick={() => onSignIn(a)} data-testid={`repository-page-login-${a.profileId}`}>
                <LogIn /> Sign in
              </Button>
            )}
            {a.actions.includes('signOut') && (
              <Button variant="outline" size="sm" disabled={disabled} aria-label={`Sign out of ${server.name} on ${nameOf(account)}`} onClick={() => onSignOut(a)} data-testid={`repository-page-logout-${a.profileId}`}>
                <LogOut /> Sign out
              </Button>
            )}
          </li>
        );
      })}
    </ul>
  );
}
