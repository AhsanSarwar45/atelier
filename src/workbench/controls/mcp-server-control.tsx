'use client';

import { useCallback, useEffect, useState, type ReactNode } from 'react';

import { LogIn, LogOut } from 'lucide-react';

import { ConnectorDot, ConnectorIcon, ConnectorLine, SignInAgain, canSignIn } from '@/components/settings/connectors/parts';
import { projectsOf } from '@/components/settings/connectors/reach';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { signOut, useConnectors } from '@/components/settings/connectors/use-connectors';
import { McpAuthBadge } from '@/components/settings/mcp-servers-panel';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { connectorName, type Connector, type ConnectorService } from '@/workbench/connectors';
import { useMcpSignIn } from '@/workbench/mcp-sign-in';
import { SYSTEM_PROFILE, type Provider, type McpServer, type McpServerList, type McpSignInStarted } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

function launchOf(s: McpServer): string {
  if (s.via) return s.via;
  return s.command ? [s.command, ...(s.args ?? [])].join(' ') : s.url ?? '';
}

/** What a server is for, with its launch line one press away, or the launch line when nothing says what it is for. */
function Subtitle({ server }: { server: McpServer }) {
  const launch = launchOf(server);
  if (!server.description) {
    return (
      <Tooltip label={launch}>
        <p className="truncate font-mono text-xs text-t-muted">{launch}</p>
      </Tooltip>
    );
  }
  return (
    <Collapsible className="min-w-0">
      <p className="truncate text-xs text-t-muted">{server.description}</p>
      <CollapsibleTriggerRow size="sm" className="mt-0.5 text-t-tertiary hover:text-t-secondary" data-testid={`mcp-launch-toggle-${server.id}`}>
        Command
      </CollapsibleTriggerRow>
      <CollapsibleContent asChild>
        <p className="break-all font-mono text-xs text-t-muted" data-testid={`mcp-launch-${server.id}`}>
          {launch}
        </p>
      </CollapsibleContent>
    </Collapsible>
  );
}

const loading = (
  <p className="flex items-center gap-2 text-sm text-t-tertiary">
    <Spinner /> Loading…
  </p>
);

/** The connector a chat's widget names by its id. */
export function ConnectorControl({ id }: { id: string }) {
  const { list, error } = useConnectors();
  if (!list) return error === null ? loading : <p role="alert" className="text-sm text-danger">{error}</p>;
  const connector = list.connectors.find((c) => c.id === id);
  return connector ? <SharedConnector connector={connector} services={list.services} /> : <p className="text-sm text-t-tertiary">Not found</p>;
}

/**
 * The MCP server a chat's widget names: a server of the account's own, or the
 * connector that took its place. `account` is the chat's account; a widget
 * from before it was named reads the default one.
 */
export function McpServerControl({ provider, id, account }: { provider: Provider; id: string; account?: string }) {
  const { list, error } = useConnectors();
  if (!list && error === null) return loading;
  const named = list?.connectors.find((c) => c.id === id) ?? list?.connectors.find((c) => c.agentName === id);
  const connector = named && <SharedConnector connector={named} services={list?.services ?? []} />;
  // A connector this account does not have leaves its name to a server of the account's own.
  const here = named && (named.id === id || projectsOf(named.accounts, { provider, profileId: account ?? SYSTEM_PROFILE }) !== null);
  return here ? connector : <AccountServer provider={provider} id={id} account={account} otherwise={connector} />;
}

function SharedConnector({ connector, services }: { connector: Connector; services: ConnectorService[] }) {
  const { signIn, dialog } = useSignInAgain(services);
  const signs = canSignIn(connector);
  const name = connectorName(connector);
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2" data-testid={`connector-control-${connector.id}`}>
      {dialog}
      <ConnectorIcon icon={connector.icon} />
      <div className="min-w-0 flex-1 basis-40">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium text-t-primary">{name}</span>
          <ConnectorDot state={connector.state} />
        </div>
        <ConnectorLine connector={connector} className="text-xs" />
      </div>
      {signs && connector.state === 'signedOut' && <SignInAgain name={name} onClick={() => signIn(connector)} />}
      {signs && connector.state !== 'signedOut' && (
        <ConfirmDialog
          trigger={
            <Button variant="outline" size="sm" className="max-md:min-h-11">
              <LogOut /> Sign out
            </Button>
          }
          title={`Sign out of ${name}?`}
          description="It stops working on every account."
          action="Sign out"
          onConfirm={() => void signOut(connector)}
        />
      )}
    </div>
  );
}

/**
 * One MCP server of the account's own, with the sign-in and sign-out its
 * settings row has. Read again whenever the window comes back, so a sign-in
 * finished in the browser shows here without drawing the chat again.
 * `otherwise` is drawn when the account has no such server.
 */
function AccountServer({ provider, id, account, otherwise }: { provider: Provider; id: string; account?: string; otherwise: ReactNode }) {
  const [servers, setServers] = useState<McpServer[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);

  const read = useCallback(() => {
    sendCommand<McpServerList>({ type: 'mcp.list', provider, scope: 'account', profileId: account })
      .then((r) => {
        setServers(r.servers);
        setProblem(null);
      })
      .catch((e: unknown) => setProblem(said(e)));
  }, [provider, account]);

  useEffect(() => {
    read();
    window.addEventListener('focus', read);
    return () => window.removeEventListener('focus', read);
  }, [read]);

  const signIn = useMcpSignIn((listed) => {
    setServers(listed.servers);
    setStatus('Signed in');
  });
  const act = async (run: () => Promise<Partial<McpSignInStarted> | unknown>, done: string) => {
    setBusy(true);
    setStatus(null);
    try {
      const r = (await run()) as Partial<McpSignInStarted> | null;
      if (r?.asksForCode) return;
      if (r?.url) window.open(r.url, '_blank', 'noopener');
      setStatus(done);
      read();
    } catch (e) {
      setStatus(`Couldn't finish: ${said(e)}`);
    } finally {
      setBusy(false);
      setConfirming(false);
    }
  };

  if (problem) return <p role="alert" className="text-sm text-danger">{problem}</p>;
  if (!servers) return loading;
  const server = servers.find((s) => s.id === id);
  if (!server) return otherwise ?? <p className="text-sm text-t-tertiary">Not found</p>;

  const signedIn = server.actions.includes('signOut');
  const signs = signedIn || server.actions.includes('signIn');
  return (
    <div className="flex flex-col gap-2">
      {signIn.dialog}
      <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2">
        <div className="min-w-0 flex-1">
          <div className="flex min-w-0 items-center gap-2">
            <span className="truncate text-sm font-medium text-t-primary">{server.name}</span>
            <McpAuthBadge server={server} />
          </div>
          <Subtitle server={server} />
        </div>
        {signs && !confirming && (signedIn ? (
          <Button variant="outline" size="sm" disabled={busy} onClick={() => setConfirming(true)}>
            <LogOut /> Sign out
          </Button>
        ) : (
          <Button
            variant="outline"
            size="sm"
            disabled={busy}
            onClick={() => void act(() => signIn.start({ provider, scope: 'account', profileId: account }, server), 'Sign-in opened in the browser')}
          >
            <LogIn /> Sign in
          </Button>
        ))}
      </div>
      {confirming && (
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="destructive"
            size="sm"
            disabled={busy}
            onClick={() => void act(() => sendCommand({ type: 'mcp.logout', provider, scope: 'account', profileId: account, id }), 'Signed out')}
          >
            Sign out of {server.name}
          </Button>
          <Button variant="ghost" size="sm" disabled={busy} onClick={() => setConfirming(false)}>
            Cancel
          </Button>
        </div>
      )}
      {status && <p className="text-xs text-t-muted" role="status">{status}</p>}
    </div>
  );
}
