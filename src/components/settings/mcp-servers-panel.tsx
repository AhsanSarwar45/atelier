/**
 * One scope's MCP servers: the list, a switch on each, sign in, remove, and a
 * form to add one — as a command or a URL, or pasted as JSON (bw-2t1c.6).
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { ChevronRight, LogIn, LogOut, Plus, Trash2 } from 'lucide-react';

import { ItemDialog, useOpenItem } from '@/components/settings/item-page';
import { KindIcon } from '@/components/settings/kind-icon';
import { McpCatalogue } from '@/components/settings/mcp-catalogue';
import { infoOfServer, McpPage } from '@/components/settings/mcp-page';
import type { Scope } from '@/components/settings/provider-settings-api';
import { SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { Textarea } from '@/components/ui/textarea';
import { Tooltip } from '@/components/ui/tooltip';
import { useToast } from '@/hooks/use-toast';
import { useMcpSignIn } from '@/workbench/mcp-sign-in';
import type { Provider, McpElsewhere, McpPlace, McpServer, McpServerList, McpSignInStarted, McpSource, SettingsScope } from '@/workbench/protocol';
import { ProviderCannot } from '@/workbench/provider-cannot';
import { useProvider } from '@/workbench/providers';
import { sendCommand } from '@/workbench/use-session';

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function wireScope(scope: Scope): SettingsScope {
  return scope.kind === 'account' ? { scope: 'account', profileId: scope.profileId } : { scope: 'project', projectPath: scope.projectPath, profileId: scope.profileId };
}

/** Defined in a file of this scope, not bundled with something else. */
function placed(s: McpServer, places: McpPlace[]): boolean {
  return places.some((p) => p.source === s.source);
}

/** What a server is started by, as one line. */
function launchOf(s: McpServer): string {
  if (s.via) return s.via;
  return s.command ? [s.command, ...(s.args ?? [])].join(' ') : s.url ?? '';
}

/**
 * What a row says underneath the name (bw-6ecp.16).
 *
 * This used to be the raw launch command, because a settings file holds
 * nothing else — no name, no description, no icon. Where the catalogue knows
 * the server, the line about what it is for goes here instead and the command
 * becomes a detail the user can open. Where it does not, the command stays:
 * something true is better than nothing.
 */
export function Subtitle({ server }: { server: McpServer }) {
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
      <CollapsibleTriggerRow size="sm" className="mt-0.5 text-t-tertiary hover:text-t-secondary" data-row-own="" data-testid={`mcp-launch-toggle-${server.id}`}>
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

/** Whether a remote server is signed in, as a badge. Nothing for a server without a sign-in. */
export function McpAuthBadge({ server }: { server: McpServer }) {
  if (!server.auth || server.notLoaded) return null;
  return (
    <Badge variant={server.auth === 'signedIn' ? 'success' : 'warning'} size="sm" data-testid={`mcp-auth-${server.id}`}>
      {server.auth === 'signedIn' ? 'Signed in' : server.auth === 'expired' ? 'Sign-in expired' : 'Not signed in'}
    </Badge>
  );
}

function AddServer({ provider, scope, places, onAdded }: { provider: Provider; scope: Scope; places: McpPlace[]; onAdded: (servers: McpServer[]) => void }) {
  const [open, setOpen] = useState(false);
  const [id, setId] = useState('');
  const [how, setHow] = useState<'command' | 'url' | 'json'>('command');
  const [source, setSource] = useState<McpSource>(places[0].source);
  const [command, setCommand] = useState('');
  const [url, setUrl] = useState('');
  const [env, setEnv] = useState('');
  const [json, setJson] = useState('');
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);

  const submit = async () => {
    setRefused(null);
    let config: Record<string, unknown>;
    try {
      if (how === 'json') {
        const parsed = JSON.parse(json) as Record<string, unknown>;
        // `{ "mcpServers": { "name": {...} } }` pasted whole names the server itself.
        const inner = parsed.mcpServers as Record<string, Record<string, unknown>> | undefined;
        if (inner && Object.keys(inner).length === 1) {
          const [name, cfg] = Object.entries(inner)[0];
          config = cfg;
          if (!id) setId(name);
          return add(name, config);
        }
        config = parsed;
      } else if (how === 'url') {
        config = { url };
      } else {
        const [cmd, ...args] = command.trim().split(/\s+/);
        config = { command: cmd, args };
        const pairs = env
          .split('\n')
          .map((l) => l.trim())
          .filter((l) => l.includes('='));
        if (pairs.length) config.env = Object.fromEntries(pairs.map((l) => [l.slice(0, l.indexOf('=')).trim(), l.slice(l.indexOf('=') + 1)]));
      }
    } catch (e) {
      setRefused(said(e));
      return;
    }
    await add(id.trim(), config);
  };

  const add = async (name: string, config: Record<string, unknown>) => {
    setBusy(true);
    try {
      const { servers } = await sendCommand<McpServerList>({ type: 'mcp.add', provider, ...wireScope(scope), source, id: name, config });
      onAdded(servers);
      setOpen(false);
      setId('');
      setCommand('');
      setUrl('');
      setEnv('');
      setJson('');
    } catch (e) {
      setRefused(said(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <Button variant="outline" size="sm" onClick={() => setOpen(true)} data-testid="mcp-add">
        <Plus /> Add server
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent shape="sheet" data-testid="mcp-add-form">
          <DialogHeader>
            <DialogTitle>Add server</DialogTitle>
            <DialogDescription className="sr-only">Add an MCP server by command, URL, or JSON</DialogDescription>
          </DialogHeader>
          <div className="space-y-3">
            <div className="flex flex-col gap-2 sm:flex-row">
              <Input aria-label="Server name" placeholder="name" value={id} onChange={(e) => setId(e.target.value)} className="font-mono text-xs sm:w-48" data-testid="mcp-add-id" />
              <Select value={how} onValueChange={(v) => setHow(v as typeof how)}>
                <SelectTrigger className="sm:w-36" aria-label="Kind">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="command">Command</SelectItem>
                  <SelectItem value="url">URL</SelectItem>
                  <SelectItem value="json">JSON</SelectItem>
                </SelectContent>
              </Select>
              {places.length > 1 && (
                <Select value={source} onValueChange={setSource}>
                  <SelectTrigger className="sm:w-52" aria-label="Where">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {places.map((p) => (
                      <SelectItem key={p.source} value={p.source}>
                        {p.label}
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              )}
            </div>
            {how === 'command' && (
              <>
                <Input aria-label="Command" placeholder="npx -y @scope/server --flag" value={command} onChange={(e) => setCommand(e.target.value)} className="font-mono text-xs" data-testid="mcp-add-command" />
                <Textarea aria-label="Environment" placeholder="API_KEY=…" value={env} onChange={(e) => setEnv(e.target.value)} rows={2} className="font-mono text-xs" spellCheck={false} />
              </>
            )}
            {how === 'url' && <Input aria-label="URL" placeholder="https://…/mcp" value={url} onChange={(e) => setUrl(e.target.value)} className="font-mono text-xs" data-testid="mcp-add-url" />}
            {how === 'json' && <Textarea aria-label="JSON" placeholder='{ "command": "…", "args": [] }' value={json} onChange={(e) => setJson(e.target.value)} rows={5} className="font-mono text-xs" spellCheck={false} />}
            {refused && (
              <p role="alert" className="text-sm text-danger">
                {refused}
              </p>
            )}
          </div>
          <DialogFooter>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button disabled={busy || (!id.trim() && how !== 'json')} onClick={() => void submit()} data-testid="mcp-add-submit">
              {busy && <Spinner size="inherit" />} Add
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

export function McpServersPanel({
  provider,
  scope,
  item,
  onItem,
  onPlugin,
}: {
  provider: Provider;
  scope: Scope;
  /** The server whose page is open. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** Opens the plugin a server comes with on the Plugins tab. */
  onPlugin?: (plugin: string) => void;
}) {
  const program = useProvider(provider)?.cliName ?? provider;
  const [open, setOpen] = useOpenItem(item, onItem);
  const [servers, setServers] = useState<McpServer[] | null>(null);
  const [places, setPlaces] = useState<McpPlace[]>([]);
  const [elsewhere, setElsewhere] = useState<McpElsewhere[]>([]);
  const [unread, setUnread] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const { toast } = useToast();
  const scopeKey = JSON.stringify(scope);

  useEffect(() => {
    let live = true;
    setUnread(null);
    sendCommand<McpServerList>({ type: 'mcp.list', provider, ...wireScope(scope) })
      .then((r) => {
        if (!live) return;
        setServers(r.servers);
        setPlaces(r.places);
        setElsewhere(r.elsewhere ?? []);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, scopeKey, attempt]);

  // A sign-in finishes in the browser, so the list is read again when this
  // window gets the focus back.
  useEffect(() => {
    const again = () => setAttempt((n) => n + 1);
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  }, []);

  const act = useCallback(
    async (key: string, run: () => Promise<McpServerList | McpSignInStarted>, done?: string) => {
      setBusy(key);
      try {
        const r = await run();
        if ('servers' in r) {
          setServers(r.servers);
          setElsewhere(r.elsewhere ?? []);
        } else if (r.asksForCode) {
          return;
        } else {
          if (r.url) window.open(r.url, '_blank', 'noopener');
          setAttempt((n) => n + 1);
        }
        if (done) toast({ title: done });
      } catch (e) {
        toast({ title: "Couldn't finish", description: said(e), variant: 'destructive' });
      } finally {
        setBusy(null);
      }
    },
    [toast],
  );
  const signIn = useMcpSignIn((listed) => {
    setServers(listed.servers);
    setElsewhere(listed.elsewhere ?? []);
    toast({ title: 'Signed in' });
  });

  if (unread) return <ReadFailed what="The MCP servers could not be loaded." why={unread} onRetry={() => setAttempt((n) => n + 1)} />;
  if (!servers) {
    return (
      <p className="flex items-center gap-2 p-3 text-sm text-t-tertiary">
        <Spinner /> Loading…
      </p>
    );
  }

  // One place for the switch column: a list with no server that can be switched has none.
  const switches = servers.some((s) => s.actions.includes('switch'));

  /** Sign in or out, for a server whose sign-in the provider lets Atelier change. */
  const signButton = (s: McpServer, key: string) =>
    s.actions.includes('signOut') ? (
      <Button
        variant="outline"
        size="sm"
        disabled={busy !== null}
        onClick={() => void act(key, () => sendCommand({ type: 'mcp.logout', provider, ...wireScope(scope), id: s.id }), 'Signed out')}
        aria-label="Sign out"
        data-testid={`mcp-logout-${s.id}`}
      >
        <LogOut /> <span className="hidden sm:inline">Sign out</span>
      </Button>
    ) : s.actions.includes('signIn') ? (
      <Button
        variant="outline"
        size="sm"
        disabled={busy !== null}
        onClick={() => void act(key, () => signIn.start({ provider, ...wireScope(scope) }, s), 'Sign-in opened in the browser')}
        aria-label="Sign in"
        data-testid={`mcp-login-${s.id}`}
      >
        <LogIn /> <span className="hidden sm:inline">Sign in</span>
      </Button>
    ) : null;
  const removeServer = (s: McpServer, key: string) =>
    act(key, () => sendCommand({ type: 'mcp.remove', provider, ...wireScope(scope), source: s.source, id: s.id }), 'Removed');
  const toggle = (s: McpServer, key: string, on: boolean) =>
    act(key, () => sendCommand({ type: 'mcp.set-enabled', provider, ...wireScope(scope), source: s.source, id: s.id, enabled: on }));

  // A plugin's page names its server bare, which is not always the id it is listed under.
  const page = open ? servers.find((s) => s.id === open) ?? servers.find((s) => s.plugin && s.name === open) : undefined;
  const key = page ? `${page.source}:${page.id}` : '';
  const dialog = (
    <ItemDialog open={!!page} onClose={() => setOpen(null)} title={page ? page.name : 'MCP server'} testId="mcp-dialog">
      {page && (
        <McpPage
          info={infoOfServer(page)}
          wide={false}
          onPlugin={onPlugin}
          actions={
            <>
              {page.actions.includes('switch') && (
                <label className="flex items-center gap-2 text-sm text-t-secondary">
                  {busy === key && <Spinner size="2xs" />}
                  On
                  <Switch
                    aria-label={`${page.id} on`}
                    checked={page.enabled}
                    disabled={busy !== null}
                    onCheckedChange={(on) => void toggle(page, key, on)}
                    data-testid={`mcp-page-enabled-${page.id}`}
                  />
                </label>
              )}
              {signButton(page, key)}
              {page.actions.includes('remove') && (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={busy !== null}
                  onClick={() => void removeServer(page, key).then(() => setOpen(null))}
                  data-testid={`mcp-page-remove-${page.id}`}
                >
                  <Trash2 /> Remove
                </Button>
              )}
            </>
          }
        />
      )}
    </ItemDialog>
  );

  return (
    <div className="space-y-4" data-testid={`mcp-servers-${provider}`}>
      {dialog}
      {signIn.dialog}
      <SettingsGroup
        title="MCP servers"
        actions={
          places.length > 0 && (
            <div className="flex items-center gap-2">
              <McpCatalogue provider={provider} scope={scope} source={places[0].source} onAdded={setServers} />
              <AddServer provider={provider} scope={scope} places={places} onAdded={setServers} />
            </div>
          )
        }
      >
        {servers.length === 0 && <p className="p-3 text-sm text-t-tertiary">None</p>}
        {servers.map((s) => {
          const key = `${s.source}:${s.id}`;
          return (
            // On a phone the row is the name and its state: the icon, the empty
            // place of a missing switch and Remove (on the server's own page) go.
            <div key={key} className="flex items-center gap-2 px-3 py-2 transition-colors hover:bg-surface-overlay/40 sm:gap-3" data-testid={`mcp-server-${s.id}`}>
              {s.actions.includes('switch') ? (
                <Checkbox
                  aria-label={`${s.id} on`}
                  checked={s.enabled}
                  disabled={busy !== null}
                  onCheckedChange={(c) => void toggle(s, key, c === true)}
                  data-testid={`mcp-enabled-${s.id}`}
                />
              ) : (
                <span className={switches ? 'size-4 shrink-0' : 'hidden size-4 sm:block'} />
              )}
              <KindIcon kind="server" src={s.icon} className="hidden sm:flex" />
              <div
                className="min-w-0 flex-1 cursor-pointer"
                role="button"
                tabIndex={0}
                aria-label={`Open ${s.name}`}
                onClick={(e) => {
                  // The command toggle inside opens itself, not the page.
                  if ((e.target as HTMLElement).closest('[data-row-own]')) return;
                  setOpen(s.id);
                }}
                onKeyDown={(e) => {
                  if (e.target === e.currentTarget && (e.key === 'Enter' || e.key === ' ')) {
                    e.preventDefault();
                    setOpen(s.id);
                  }
                }}
                data-testid={`mcp-open-${s.id}`}
              >
                {/* Wraps: on a phone the badges go below the name, not over it. */}
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1 [&>*]:shrink-0">
                  <Tooltip label={s.id}>
                    <span className="max-w-full !shrink truncate text-sm font-medium text-t-primary">{s.name}</span>
                  </Tooltip>
                  {s.title && s.title.toLowerCase() !== s.id.toLowerCase() && <span className="max-w-full !shrink truncate text-xs text-t-tertiary">{s.title}</span>}
                  <Badge variant="outline" size="sm">
                    {s.transport}
                  </Badge>
                  {(scope.kind === 'project' || !placed(s, places)) && (
                    <Badge variant="secondary" size="sm" data-testid={`mcp-source-${s.id}`}>
                      {s.from}
                    </Badge>
                  )}
                  {s.approval === 'pending' && (
                    <Badge variant="warning" size="sm">
                      Not yet approved
                    </Badge>
                  )}
                  {s.duplicateOf && (
                    <Tooltip label={`${program} runs ${s.duplicateOf} in its place`}>
                      <Badge variant="outline" size="sm" data-testid={`mcp-duplicate-${s.id}`}>
                        Duplicate
                      </Badge>
                    </Tooltip>
                  )}
                  {s.notLoaded && (
                    <Tooltip label={s.notLoaded}>
                      <Badge variant="outline" size="sm" data-testid={`mcp-not-loaded-${s.id}`}>
                        Not loaded
                      </Badge>
                    </Tooltip>
                  )}
                  <McpAuthBadge server={s} />
                  {busy === key && <Spinner size="2xs" className="text-t-muted" />}
                </div>
                <Subtitle server={s} />
              </div>
              {signButton(s, key)}
              <Button variant="ghost" size="sm" className="hidden sm:inline-flex" aria-label={`Open ${s.name}`} onClick={() => setOpen(s.id)} tabIndex={-1}>
                <ChevronRight />
              </Button>
              <ChevronRight aria-hidden className="size-4 shrink-0 text-t-muted sm:hidden" />
              {!s.actions.includes('remove') ? (
                <span className="hidden size-8 sm:block" />
              ) : (
                <Button
                variant="ghost"
                size="sm"
                className="hidden sm:inline-flex"
                aria-label={`Remove ${s.id}`}
                disabled={busy !== null}
                onClick={() => void removeServer(s, key)}
                data-testid={`mcp-remove-${s.id}`}
              >
                <Trash2 />
              </Button>
              )}
            </div>
          );
        })}
        {servers.some((s) => s.transport !== 'stdio') && <ProviderCannot provider={provider} ability="mcpSignIn" className="p-3" />}
      </SettingsGroup>
      {elsewhere.length > 0 && (
        <SettingsGroup
          title="On another account"
          description="Not loaded on this account"
          data-testid={`mcp-elsewhere-${provider}`}
        >
          {elsewhere.map((e) => {
            const s = e.server;
            const key = `elsewhere:${e.account}:${s.id}`;
            return (
              <div key={key} className="flex items-center gap-3 px-3 py-2" data-testid={`mcp-elsewhere-${s.id}`}>
                <KindIcon kind="server" src={s.icon} />
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="truncate text-sm font-medium text-t-secondary">{s.id}</span>
                    <Badge variant="outline" size="sm">
                      {s.transport}
                    </Badge>
                    <Badge variant="secondary" size="sm">
                      {e.accountName}
                    </Badge>
                    {busy === key && <Spinner size="2xs" className="text-t-muted" />}
                  </div>
                  <Subtitle server={s} />
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  disabled={busy !== null || places.length === 0}
                  onClick={() =>
                    void act(
                      key,
                      () =>
                        sendCommand<McpServerList>({
                          type: 'mcp.add',
                          provider,
                          ...wireScope(scope),
                          source: places[0].source,
                          id: s.id,
                          config: s.config,
                        }),
                      `${s.id} added to this account`,
                    )
                  }
                  data-testid={`mcp-copy-here-${s.id}`}
                >
                  <Plus /> Add here
                </Button>
              </div>
            );
          })}
        </SettingsGroup>
      )}
    </div>
  );
}
