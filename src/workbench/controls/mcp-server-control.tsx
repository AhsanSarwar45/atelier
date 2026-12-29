'use client';

import { useCallback, useEffect, useState } from 'react';

import { LogIn, LogOut } from 'lucide-react';

import { McpAuthBadge, Subtitle } from '@/components/settings/mcp-servers-panel';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { useMcpSignIn } from '@/workbench/mcp-sign-in';
import type { Provider, McpServer, McpServerList, McpSignInStarted } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

/**
 * One MCP server of the account, with the sign-in and sign-out its settings
 * row has. Read again whenever the window comes back, so a sign-in finished
 * in the browser shows here without drawing the chat again. `account` is the
 * chat's account; a widget from before it was named reads the default one.
 */
export function McpServerControl({ provider, id, account }: { provider: Provider; id: string; account?: string }) {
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
  if (!servers) {
    return (
      <p className="flex items-center gap-2 text-sm text-t-tertiary">
        <Spinner /> Loading…
      </p>
    );
  }
  const server = servers.find((s) => s.id === id);
  if (!server) return <p className="text-sm text-t-tertiary">Not found</p>;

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
