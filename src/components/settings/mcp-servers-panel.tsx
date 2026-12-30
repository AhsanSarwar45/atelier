/**
 * "Only on this account": the MCP servers an account of a provider has of its
 * own, from the provider's settings, its website or a plugin. Each is switched
 * for Atelier's chats, signed in to or removed here, or imported as a
 * connector for every account.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { Download, LogIn, LogOut, Trash2 } from 'lucide-react';

import { importServers, readImportRows } from '@/components/settings/connectors/import-sheet';
import { OpenRow, RowSwitch } from '@/components/settings/connectors/parts';
import { projectsOf } from '@/components/settings/connectors/reach';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { ItemDialog, useOpenItem } from '@/components/settings/item-page';
import { KindIcon } from '@/components/settings/kind-icon';
import { infoOfServer, McpPage } from '@/components/settings/mcp-page';
import { SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { useToast } from '@/hooks/use-toast';
import type { OwnServer } from '@/workbench/connectors';
import { useMcpSignIn } from '@/workbench/mcp-sign-in';
import type { McpPlace, McpServer, McpServerList, McpSignInStarted, Provider } from '@/workbench/protocol';
import { ProviderCannot } from '@/workbench/provider-cannot';
import { useProvider, useProviderName } from '@/workbench/providers';
import { sendCommand } from '@/workbench/use-session';

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Why a switch cannot be used. */
export const NOT_SWITCHABLE = 'This provider cannot leave a server out of one chat';

/** Whether a remote server is signed in, as a badge. Nothing for a server without a sign-in. */
export function McpAuthBadge({ server }: { server: McpServer }) {
  if (!server.auth || server.notLoaded) return null;
  return (
    <Badge variant={server.auth === 'signedIn' ? 'success' : 'warning'} size="sm" data-testid={`mcp-auth-${server.id}`}>
      {server.auth === 'signedIn' ? 'Signed in' : server.auth === 'expired' ? 'Sign-in expired' : 'Not signed in'}
    </Badge>
  );
}

const keyOf = (s: Pick<McpServer, 'source' | 'id'>) => `${s.source}/${s.id}`;

export function McpServersPanel({
  provider,
  profileId,
  item,
  onItem,
  onPlugin,
}: {
  provider: Provider;
  profileId: string;
  /** The server whose page is open. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** Opens the plugin a server comes with on the Plugins tab. */
  onPlugin?: (plugin: string) => void;
}) {
  const program = useProvider(provider)?.cliName ?? provider;
  const providerName = useProviderName(provider);
  const [open, setOpen] = useOpenItem(item, onItem);
  const [servers, setServers] = useState<McpServer[] | null>(null);
  const [places, setPlaces] = useState<McpPlace[]>([]);
  const [own, setOwn] = useState<Record<string, OwnServer> | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const { toast } = useToast();
  const { list } = useConnectors();
  const account = { provider, profileId };
  const where = { provider, scope: 'account', profileId } as const;
  /** A connector the account gets can stand in the place of one of its own servers. */
  const shared = list?.connectors.map((c) => c.id + JSON.stringify(projectsOf(c.accounts, account))).join();

  useEffect(() => {
    let live = true;
    setUnread(null);
    sendCommand<McpServerList>({ type: 'mcp.list', provider, scope: 'account', profileId })
      .then((r) => {
        if (!live) return;
        setServers(r.servers);
        setPlaces(r.places);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
  }, [provider, profileId, attempt]);

  useEffect(() => {
    let live = true;
    sendCommand<{ servers: Record<string, OwnServer> }>({ type: 'connectors.own', provider, profileId })
      .then((r) => live && setOwn(r.servers))
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
  }, [provider, profileId, attempt, shared]);

  // A sign-in finishes in the browser, so the list is read again when this
  // window gets the focus back.
  const again = useCallback(() => setAttempt((n) => n + 1), []);
  useEffect(() => {
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  }, [again]);

  /** Runs one change, and says when it was refused. */
  const act = async (key: string, failed: string, run: () => Promise<void>) => {
    setBusy(key);
    try {
      await run();
    } catch (e) {
      toast({ title: `Couldn’t ${failed}. Try again.`, description: said(e), variant: 'destructive' });
    } finally {
      setBusy(null);
    }
  };
  const change = async (command: Promise<McpServerList>, done?: string) => {
    setServers((await command).servers);
    if (done) toast({ title: done });
  };
  const signIn = useMcpSignIn((listed) => {
    setServers(listed.servers);
    toast({ title: 'Signed in' });
  });

  const heading = 'Only on this account';
  if (unread) return <ReadFailed what="Couldn’t load the account’s own servers." why={unread} onRetry={again} />;
  if (!servers || !own) {
    return (
      <SettingsGroup title={heading}>
        <Spinner label="Loading…" className="p-3" />
      </SettingsGroup>
    );
  }
  if (servers.length === 0) return null;

  const signOutOf = (s: McpServer) => act(keyOf(s), 'sign out', () => change(sendCommand({ type: 'mcp.logout', ...where, id: s.id }), 'Signed out'));
  const signInTo = (s: McpServer) =>
    act(keyOf(s), 'sign in', async () => {
      const started: McpSignInStarted = await signIn.start(where, s);
      // Its dialog has the page's link and takes the code.
      if (started.asksForCode) return;
      if (started.url) window.open(started.url, '_blank', 'noopener');
      toast({ title: 'Sign-in opened in the browser' });
      again();
    });
  const remove = (s: McpServer) => act(keyOf(s), 'remove the server', () => change(sendCommand({ type: 'mcp.remove', ...where, source: s.source, id: s.id }), 'Removed'));
  const importIt = (s: McpServer) =>
    act(keyOf(s), 'import the connector', async () => {
      const row = (await readImportRows()).find((r) => r.copies.some((copy) => copy.provider === provider && copy.profileId === profileId && keyOf(copy) === keyOf(s)));
      if (!row) throw new Error('It is not on this account any more.');
      if (!(await importServers([row.key]))) return;
      toast({ title: `${row.name} imported` });
      again();
    });

  /** The switch of a server: Atelier's own for its chats alone, or else the provider's. */
  const switchOf = (s: McpServer) => {
    const its = own[keyOf(s)];
    if (!its?.switchable && s.actions.includes('switch')) {
      return {
        on: s.enabled,
        set: (on: boolean) => act(keyOf(s), 'change the server', () => change(sendCommand({ type: 'mcp.set-enabled', ...where, source: s.source, id: s.id, enabled: on }))),
      };
    }
    return {
      on: its?.on ?? s.enabled,
      why: its?.switchable ? undefined : NOT_SWITCHABLE,
      set: (on: boolean) =>
        act(keyOf(s), 'change the server', async () => {
          await sendCommand({ type: 'connectors.own.switch', provider, profileId, source: s.source, id: s.id, on });
          setOwn((was) => was && { ...was, [keyOf(s)]: { ...was[keyOf(s)]!, on } });
        }),
    };
  };
  const from = (s: McpServer) => (places.some((p) => p.source === s.source) ? `${providerName} settings` : s.from);

  /** Sign in or out, for a server whose sign-in the provider lets Atelier change. */
  const signButton = (s: McpServer) => {
    const out = s.actions.includes('signOut');
    if (!out && !s.actions.includes('signIn')) return null;
    const words = out ? 'Sign out' : 'Sign in';
    return (
      <Button
        variant="outline"
        size="sm"
        className="relative shrink-0 max-md:min-h-11"
        disabled={busy !== null}
        aria-label={`${words} ${out ? 'of' : 'to'} ${s.name}`}
        onClick={() => void (out ? signOutOf(s) : signInTo(s))}
        data-testid={`mcp-${out ? 'logout' : 'login'}-${s.id}`}
      >
        {out ? <LogOut /> : <LogIn />} {words}
      </Button>
    );
  };

  // A plugin's page names its server bare, which is not always the id it is listed under.
  const page = open ? servers.find((s) => s.id === open) ?? servers.find((s) => s.plugin && s.name === open) : undefined;
  const paged = page && switchOf(page);

  return (
    <div data-testid={`mcp-servers-${provider}`}>
      <ItemDialog open={!!page} onClose={() => setOpen(null)} title={page?.name ?? heading} testId="mcp-dialog">
        {page && paged && (
          <McpPage
            info={{ ...infoOfServer(page), from: from(page) }}
            onPlugin={onPlugin}
            actions={
              <>
                <RowSwitch label={`${page.name} on this account`} checked={paged.on} disabled={busy !== null} why={paged.why} onChange={(on) => void paged.set(on)} testId={`mcp-page-enabled-${page.id}`} />
                {signButton(page)}
                {page.actions.includes('remove') && (
                  <Button variant="outline" size="sm" disabled={busy !== null} onClick={() => void remove(page).then(() => setOpen(null))} data-testid={`mcp-page-remove-${page.id}`}>
                    <Trash2 /> Remove
                  </Button>
                )}
              </>
            }
          />
        )}
      </ItemDialog>
      {signIn.dialog}
      <SettingsGroup title={heading}>
        {servers.map((s) => {
          const key = keyOf(s);
          const its = own[key];
          const { on, why, set } = switchOf(s);
          return (
            <OpenRow key={key} label={`Open ${s.name}`} onOpen={() => setOpen(s.id)} openTestId={`mcp-open-${s.id}`} data-testid={`mcp-server-${s.id}`}>
              <KindIcon kind="server" src={s.icon} />
              <div className="flex min-w-0 flex-1 flex-col gap-2 md:flex-row md:items-center md:gap-4">
                <div className="min-w-0 md:w-52 md:shrink-0">
                  <p className="truncate text-sm font-medium text-t-primary" title={s.id}>
                    {s.title ?? s.name}
                  </p>
                  <p className="truncate text-xs text-t-muted" data-testid={`mcp-source-${s.id}`}>
                    {from(s)}
                  </p>
                </div>
                {/* Taken out when it is empty, so a phone's row does not keep a gap for it. */}
                <div className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 empty:hidden">
                  {its?.replacedBy && (
                    <Badge variant="secondary" className="max-w-full font-normal" data-testid={`mcp-replaced-${s.id}`}>
                      <span className="truncate">Replaced by {its.replacedBy.name}</span>
                    </Badge>
                  )}
                  {s.approval === 'pending' && (
                    <Badge variant="warning" size="sm">
                      Not yet approved
                    </Badge>
                  )}
                  {s.duplicateOf && (
                    <Tooltip label={`${program} runs ${s.duplicateOf} in its place`}>
                      <Badge variant="outline" size="sm" className="relative" data-testid={`mcp-duplicate-${s.id}`}>
                        Duplicate
                      </Badge>
                    </Tooltip>
                  )}
                  {s.notLoaded && (
                    <Tooltip label={s.notLoaded}>
                      <Badge variant="outline" size="sm" className="relative" data-testid={`mcp-not-loaded-${s.id}`}>
                        Not loaded
                      </Badge>
                    </Tooltip>
                  )}
                  <McpAuthBadge server={s} />
                  {its?.importable && (
                    <Button variant="outline" size="sm" className="relative max-md:min-h-11" disabled={busy !== null} aria-label={`Import ${s.name}`} onClick={() => void importIt(s)} data-testid={`mcp-import-${s.id}`}>
                      <Download /> Import
                    </Button>
                  )}
                  {signButton(s)}
                  {busy === key && <Spinner size="2xs" className="text-t-muted" />}
                </div>
              </div>
              {s.actions.includes('remove') && (
                <Button
                  variant="ghost"
                  mode="icon"
                  size="sm"
                  className="relative max-md:hidden"
                  aria-label={`Remove ${s.name}`}
                  disabled={busy !== null}
                  onClick={() => void remove(s)}
                  data-testid={`mcp-remove-${s.id}`}
                >
                  <Trash2 />
                </Button>
              )}
              <RowSwitch label={`${s.name} on this account`} checked={on} disabled={busy !== null} why={why} onChange={(next) => void set(next)} testId={`mcp-enabled-${s.id}`} />
            </OpenRow>
          );
        })}
        {servers.some((s) => s.transport !== 'stdio') && <ProviderCannot provider={provider} ability="mcpSignIn" className="p-3" />}
      </SettingsGroup>
    </div>
  );
}
