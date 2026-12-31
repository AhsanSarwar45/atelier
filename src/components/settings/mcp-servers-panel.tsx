/**
 * "Only on this account": the MCP servers an account of a provider has of its
 * own, from the provider's settings, its website or a plugin. Each is switched
 * for Atelier's chats, signed in to or removed here, or made a connector that
 * other accounts can have too. One that a connector stands for is not listed.
 */
'use client';

import { useCallback, useEffect, useState, type ReactNode } from 'react';

import { LogIn, LogOut, Share2, Trash2 } from 'lucide-react';

import { ConnectorSheet } from '@/components/settings/connectors/connector-sheet';
import { importServers, readImportRows } from '@/components/settings/connectors/import-sheet';
import { ConnectorIcon, OpenRow, RowSwitch } from '@/components/settings/connectors/parts';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { ItemDialog, useOpenItem } from '@/components/settings/item-page';
import { AUTH, infoOfServer, McpPage } from '@/components/settings/mcp-page';
import { SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { useToast } from '@/hooks/use-toast';
import { cn } from '@/lib/utils';
import type { OwnServer } from '@/workbench/connectors';
import { useMcpSignIn } from '@/workbench/mcp-sign-in';
import type { McpPlace, McpServer, McpServerList, McpSignInStarted, Provider } from '@/workbench/protocol';
import { ProviderCannot } from '@/workbench/provider-cannot';
import { useProvider, useProviderName } from '@/workbench/providers';
import { changes, onChange } from '@/workbench/synced';
import { sendCommand } from '@/workbench/use-session';

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** Why a switch cannot be used. */
export const NOT_SWITCHABLE = 'This provider cannot leave a server out of one chat';

const keyOf = (s: Pick<McpServer, 'source' | 'id'>) => `${s.source}/${s.id}`;

export function McpServersPanel({
  provider,
  profileId,
  item,
  onItem,
  onPlugin,
  only,
  none,
}: {
  provider: Provider;
  profileId: string;
  /** The server whose page is open. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** Opens the plugin a server comes with on the Plugins tab. */
  onPlugin?: (plugin: string) => void;
  /** The one server a chat shows. */
  only?: string;
  /** What is drawn when there is nothing to list. It is given the connector that stands for the one server. */
  none?: (connector: string | null) => ReactNode;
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
  /** The connector just made of a server: its sheet says which accounts have it. */
  const [made, setMade] = useState<{ id: string; signedIn: boolean } | null>(null);
  const signInToMade = useSignInAgain(list?.services ?? [], () => setMade((was) => was && { ...was, signedIn: true }));
  const where = { provider, scope: 'account', profileId } as const;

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
  }, [provider, profileId, attempt]);

  // A sign-in finishes in the browser, and a server is not listed any more once
  // a connector stands for it.
  const again = useCallback(() => setAttempt((n) => n + 1), []);
  useEffect(() => {
    const stop = onChange(changes.connectors, again);
    window.addEventListener('focus', again);
    return () => {
      stop();
      window.removeEventListener('focus', again);
    };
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

  const heading = only === undefined ? 'Only on this account' : undefined;
  if (unread) return <ReadFailed what="Couldn’t load the account’s own servers." why={unread} onRetry={again} />;
  if (!servers || !own) {
    return (
      <SettingsGroup title={heading} className={only === undefined ? undefined : 'mb-0'}>
        <Spinner label="Loading…" className="p-3" />
      </SettingsGroup>
    );
  }
  const connectorFor = (s: McpServer) => own[keyOf(s)]?.replacedBy ?? null;
  const asked = only === undefined ? servers : servers.filter((s) => s.id === only);
  const listed = asked.filter((s) => connectorFor(s) === null);

  const signOutOf = (s: McpServer) =>
    act(keyOf(s), 'sign out', async () => {
      await sendCommand({ type: 'mcp.logout', ...where, id: s.id });
      toast({ title: 'Signed out' });
      again();
    });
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
  const share = (s: McpServer) =>
    act(keyOf(s), 'use the server in other accounts', async () => {
      const row = (await readImportRows()).find((r) => r.copies.some((copy) => copy.provider === provider && copy.profileId === profileId && keyOf(copy) === keyOf(s)));
      if (!row) throw new Error('It is not on this account any more.');
      const before = new Set(list?.connectors.map((c) => c.id));
      const after = await importServers([row.key]);
      again();
      const connector = after?.connectors.find((c) => !before.has(c.id));
      if (!connector) return;
      // The provider keeps its own sign-in, so Atelier needs one.
      const signedIn = connector.state !== 'signedOut';
      setMade({ id: connector.id, signedIn });
      if (!signedIn) signInToMade.signIn(connector);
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

  /** The copy the provider runs in place of this one: the first that is not off in Atelier. */
  const copyInPlaceOf = (s: McpServer) => {
    if (!s.duplicateOf) return undefined;
    const isOff = (one: McpServer) => own[keyOf(one)]?.on === false || connectorFor(one) !== null;
    const first = servers.find((one) => one.id === s.duplicateOf);
    if (!first || !isOff(first)) return s.duplicateOf;
    const next = servers.find((one) => one.duplicateOf === s.duplicateOf && !isOff(one));
    return next === s ? undefined : next?.id;
  };

  /** What a row says about a server, after where it comes from: the first that holds. */
  const stateOf = (s: McpServer): { kind: string; text: string; why?: string; warns?: boolean } | null => {
    if (s.notLoaded) return { kind: 'not-loaded', text: 'Not loaded', why: s.notLoaded };
    const copy = copyInPlaceOf(s);
    if (copy) return { kind: 'duplicate', text: 'Duplicate', why: `${program} runs ${copy} in its place` };
    if (s.approval === 'pending') return { kind: 'approval', text: 'Not yet approved', warns: true };
    return s.auth ? { kind: 'auth', text: AUTH[s.auth], warns: s.auth !== 'signedIn' } : null;
  };

  /** The words a row says on hover, for the server's page: a phone has no hover. */
  const standingOf = (s: McpServer) => {
    const absent = stateOf(s)?.why;
    if (absent) return { label: 'Not in chats', value: absent };
    const { on, why } = switchOf(s);
    return why === undefined ? undefined : { label: on ? 'Always on' : 'Always off', value: why };
  };

  const shareButton = (s: McpServer, testId: string, className?: string) =>
    list && own[keyOf(s)]?.importable && (
      <Button variant="outline" size="sm" className={className} disabled={busy !== null} aria-label={`Use ${s.name} in other accounts`} onClick={() => void share(s)} data-testid={`${testId}-${s.id}`}>
        <Share2 /> Use in other accounts
      </Button>
    );
  const signInButton = (s: McpServer, testId: string, className?: string) =>
    s.actions.includes('signIn') && (
      <Button variant="outline" size="sm" className={className} disabled={busy !== null} aria-label={`Sign in to ${s.name}`} onClick={() => void signInTo(s)} data-testid={`${testId}-${s.id}`}>
        <LogIn /> Sign in
      </Button>
    );

  // A plugin's page names its server bare, which is not always the id it is listed under.
  const opened = open ? servers.find((s) => s.id === open) ?? servers.find((s) => s.plugin && s.name === open) : undefined;
  const page = opened && connectorFor(opened) === null ? opened : undefined;
  const paged = page && switchOf(page);
  const closeConnector = () => {
    setMade(null);
    if (open) setOpen(null);
  };

  return (
    <div data-testid={`mcp-servers-${provider}`}>
      <ItemDialog open={!!page} onClose={() => setOpen(null)} title={page?.name ?? 'MCP server'} testId="mcp-dialog">
        {page && paged && (
          <McpPage
            info={{ ...infoOfServer(page), icon: page.icon ?? own[keyOf(page)]?.icon ?? undefined, from: from(page), standing: standingOf(page) }}
            onPlugin={onPlugin}
            actions={
              <>
                <RowSwitch label={`${page.name} on this account`} checked={paged.on} disabled={busy !== null} why={paged.why} onChange={(on) => void paged.set(on)} testId={`mcp-page-enabled-${page.id}`} />
                {shareButton(page, 'mcp-page-share')}
                {signInButton(page, 'mcp-page-login')}
                {page.actions.includes('signOut') && (
                  <Button variant="outline" size="sm" disabled={busy !== null} aria-label={`Sign out of ${page.name}`} onClick={() => void signOutOf(page)} data-testid={`mcp-page-logout-${page.id}`}>
                    <LogOut /> Sign out
                  </Button>
                )}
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
      {signInToMade.dialog}
      <ConnectorSheet id={made?.signedIn ? made.id : (opened && connectorFor(opened)) ?? null} onClose={closeConnector} />
      {listed.length === 0 && none?.(asked[0] ? connectorFor(asked[0]) : null)}
      {listed.length > 0 && (
        <SettingsGroup title={heading} className={only === undefined ? undefined : 'mb-0'}>
          {listed.map((s) => {
            const key = keyOf(s);
            const { on, why, set } = switchOf(s);
            const state = stateOf(s);
            // Asked for by itself, a server the provider knows no sign-in state of can still need one.
            const mayNeed = state?.warns || (only !== undefined && !state);
            const signingIn = mayNeed && signInButton(s, 'mcp-login', cn('relative', only === undefined && 'max-md:hidden'));
            // By itself on a phone, a server shows the one thing it needs.
            const buttonSays = only !== undefined && signingIn && 'max-md:hidden';
            return (
              <OpenRow key={key} label={`Open ${s.name}`} onOpen={() => setOpen(s.id)} openTestId={`mcp-open-${s.id}`} data-testid={`mcp-server-${s.id}`}>
                <ConnectorIcon icon={s.icon ?? own[key]?.icon ?? null} />
                <div className="min-w-0 flex-1">
                  <p className="truncate text-sm font-medium text-t-primary" title={s.id}>
                    {s.title ?? s.name}
                  </p>
                  <p className="truncate text-xs text-t-muted">
                    <span data-testid={`mcp-source-${s.id}`}>{from(s)}</span>
                    {state && (
                      <span className={cn(buttonSays)}>
                        {' · '}
                        <Tooltip label={state.why}>
                          <span className={cn(state.why && 'md:relative', state.warns && on && 'text-warning')} data-testid={`mcp-${state.kind}-${s.id}`}>
                            {state.text}
                          </span>
                        </Tooltip>
                      </span>
                    )}
                  </p>
                </div>
                {busy === key && <Spinner size="2xs" className="text-t-muted" />}
                {/* A phone has them on the server's page. */}
                {shareButton(s, 'mcp-share', 'relative max-md:hidden')}
                {signingIn}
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
                <div className={cn('contents', buttonSays)}>
                  <RowSwitch label={`${s.name} on this account`} checked={on} disabled={busy !== null} why={why} onChange={(next) => void set(next)} testId={`mcp-enabled-${s.id}`} />
                </div>
              </OpenRow>
            );
          })}
          {listed.some((s) => s.transport !== 'stdio') && <ProviderCannot provider={provider} ability="mcpSignIn" className="p-3" />}
        </SettingsGroup>
      )}
    </div>
  );
}
