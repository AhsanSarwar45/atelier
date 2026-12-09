/**
 * One scope's plugins and the marketplaces they come from (bw-2t1c.8,
 * bw-nin9.2), for Claude and for a Codex account (bw-anxb.3). Skills, agents,
 * hooks, output styles and rules are files, and live under Agent files.
 */
'use client';

import { useCallback, useEffect, useState, type KeyboardEvent } from 'react';

import Link from 'next/link';

import { ChevronRight, Plus, Trash2 } from 'lucide-react';

import { ItemDialog, useOpenItem } from '@/components/settings/item-page';
import { KindIcon } from '@/components/settings/kind-icon';
import { wireScope } from '@/components/settings/mcp-servers-panel';
import { PluginCatalogue } from '@/components/settings/plugin-catalogue';
import { PluginPage } from '@/components/settings/plugin-page';
import type { Scope } from '@/components/settings/provider-settings-api';
import { SettingsGroup } from '@/components/settings/section';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import { Tooltip } from '@/components/ui/tooltip';
import { useToast } from '@/hooks/use-toast';
import type { Provider, ExtensionItem, ExtensionKind, ExtensionKindList } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

function said(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A plugin's or marketplace's name, version, marketplace and description. */
export function ExtensionSummary({ item, project = false, busy = false }: { item: ExtensionItem; project?: boolean; busy?: boolean }) {
  const detail = item.description ?? '';
  return (
    <>
      {/* Wraps: on a phone the badges go below the name, not over it. */}
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1 [&>*]:shrink-0">
        <span className="max-w-full !shrink truncate text-sm font-medium text-t-primary">{item.name}</span>
        {item.version && (
          <Badge variant="outline" size="sm">
            {item.version}
          </Badge>
        )}
        {item.marketplace && (
          <Badge variant="secondary" size="sm">
            {item.marketplace}
          </Badge>
        )}
        {item.source && project && (
          <Badge variant="secondary" size="sm">
            {item.source === 'user' ? 'Account' : 'Project'}
          </Badge>
        )}
        {busy && <Spinner size="2xs" className="text-t-muted" />}
      </div>
      {detail && (
        <Tooltip label={detail}>
          <p className="truncate text-xs text-t-muted">{detail}</p>
        </Tooltip>
      )}
    </>
  );
}

const KIND_NAME: Record<ExtensionKind, string> = {
  plugins: 'Plugins',
  marketplaces: 'Marketplaces',
};

/** `refreshing`: Codex is still fetching its remote plugin catalogue, so the
 * list is what it answered without it, and is asked for again shortly. */
type Kinds = { kinds: ExtensionKindList[]; refreshing?: boolean };

/** How often a list answered while the catalogue is fetched is asked for again. */
const REFRESH_EVERY_MS = 5_000;

function AddOne({
  title,
  what,
  placeholder,
  testid,
  onAdd,
}: {
  /** The sheet's heading, so the user knows what they have opened. */
  title: string;
  /** What to type, in words: the placeholder alone was an incantation. */
  what: string;
  placeholder: string;
  testid: string;
  onAdd: (value: string) => Promise<void>;
}) {
  const [open, setOpen] = useState(false);
  const [value, setValue] = useState('');
  const [busy, setBusy] = useState(false);
  const go = async () => {
    setBusy(true);
    try {
      await onAdd(value.trim());
      setValue('');
      setOpen(false);
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      <Button variant="outline" size="sm" onClick={() => setOpen(true)} data-testid={testid}>
        <Plus /> Add
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent shape="sheet" data-testid={`${testid}-form`}>
          <DialogHeader>
            <DialogTitle>{title}</DialogTitle>
            <DialogDescription className="sr-only">{what}</DialogDescription>
          </DialogHeader>
          <Input
            aria-label={placeholder}
            placeholder={placeholder}
            value={value}
            onChange={(e) => setValue(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && value.trim()) void go();
            }}
            className="font-mono text-xs"
            autoFocus
            data-testid={`${testid}-input`}
          />
          <DialogFooter>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button disabled={busy || !value.trim()} onClick={() => void go()} data-testid={`${testid}-submit`}>
              {busy && <Spinner size="inherit" />} Add
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

export function ExtensionsPanel({
  provider,
  scope,
  item: openItem,
  onItem,
  onServer,
}: {
  provider: Provider;
  scope: Scope;
  /** The plugin whose page is open. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** Opens one of a plugin's MCP servers on the MCP servers tab. */
  onServer?: (name: string) => void;
}) {
  const [open, setOpen] = useOpenItem(openItem, onItem);
  const [kinds, setKinds] = useState<ExtensionKindList[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const { toast } = useToast();
  // Codex plugins belong to the account: a project shows the account's, fixed.
  const fixed = provider === 'codex' && scope.kind === 'project';
  const scopeKey = JSON.stringify(scope);
  const wire = wireScope(scope);

  useEffect(() => {
    let live = true;
    setUnread(null);
    sendCommand<Kinds>({ type: 'extensions.list', provider, ...wireScope(scope) })
      .then((r) => {
        if (!live) return;
        setKinds(r.kinds);
        setRefreshing(r.refreshing === true);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, scopeKey, attempt]);

  // Asked again until Codex has the catalogue; the list stays on screen meanwhile.
  useEffect(() => {
    if (!refreshing) return;
    const again = setTimeout(() => setAttempt((n) => n + 1), REFRESH_EVERY_MS);
    return () => clearTimeout(again);
  }, [refreshing, kinds]);

  const act = useCallback(
    async (key: string, run: () => Promise<Kinds & { ok?: boolean; output?: string }>, done?: string) => {
      setBusy(key);
      try {
        const r = await run();
        setKinds(r.kinds);
        setRefreshing(r.refreshing === true);
        if (r.ok === false) toast({ title: "Couldn't finish", description: r.output, variant: 'destructive' });
        else if (done) toast({ title: done });
      } catch (e) {
        toast({ title: "Couldn't finish", description: said(e), variant: 'destructive' });
      } finally {
        setBusy(null);
      }
    },
    [toast],
  );

  if (unread) return <ReadFailed what="Extensions unavailable" why={unread} onRetry={() => setAttempt((n) => n + 1)} />;
  if (!kinds) {
    return (
      <p className="flex items-center gap-2 p-3 text-sm text-t-tertiary">
        <Spinner /> Loading…
      </p>
    );
  }

  const remove = (kind: ExtensionKind, item: ExtensionItem) => {
    const key = `${kind}:${item.id}`;
    if (kind === 'plugins') return act(key, () => sendCommand({ type: 'plugin.uninstall', provider, ...wire, id: item.id }), 'Uninstalled');
    return act(key, () => sendCommand({ type: 'marketplace.remove', provider, ...wire, name: item.id }), 'Removed');
  };
  const toggle = (item: ExtensionItem, on: boolean) =>
    act(`plugins:${item.id}`, () => sendCommand({ type: 'plugin.set-enabled', provider, ...wire, id: item.id, enabled: on }));

  const plugins = kinds.find((k) => k.kind === 'plugins')?.items ?? [];
  // A link may name a plugin by `name@market` or by its bare name.
  const page = open ? plugins.find((p) => p.id === open) ?? plugins.find((p) => p.name === open) : undefined;
  const key = page ? `plugins:${page.id}` : '';
  const dialog = (
    <ItemDialog open={!!page} onClose={() => setOpen(null)} title={page?.name ?? 'Plugin'} testId="plugin-dialog">
      {page && (
        <PluginPage
          provider={provider}
          // A project's Codex plugin is the account's, and read there.
          scope={fixed ? { kind: 'account' } : scope}
          summary={page}
          wide={false}
          // A switched-off plugin's servers are not listed, so there is nothing to open.
          onServer={page.enabled !== false ? onServer : undefined}
          actions={
            fixed ? undefined : <>
              <label className="flex items-center gap-2 text-sm text-t-secondary">
                {busy === key && <Spinner size="2xs" />}
                On
                <Switch
                  aria-label={`${page.name} on`}
                  checked={page.enabled !== false}
                  disabled={busy !== null}
                  onCheckedChange={(on) => void toggle(page, on)}
                  data-testid={`plugin-page-enabled-${page.id}`}
                />
              </label>
              {page.removable !== false && (
                <Button
                  variant="outline"
                  size="sm"
                  disabled={busy !== null}
                  onClick={() => void remove('plugins', page).then(() => setOpen(null))}
                  data-testid={`plugin-page-remove-${page.id}`}
                >
                  <Trash2 /> Uninstall
                </Button>
              )}
            </>
          }
        />
      )}
    </ItemDialog>
  );

  return (
    <div className="space-y-4" data-testid={`extensions-${provider}`}>
      {dialog}
      {refreshing && (
        <p className="flex items-center gap-2 text-xs text-t-tertiary" data-testid="plugin-catalogue-refreshing">
          <Spinner size="2xs" /> Updating the plugin catalogue
        </p>
      )}
      {kinds.map(({ kind, items }) => {
        const actions = fixed ? (
          <Button asChild variant="outline" size="sm">
            <Link href="/settings?section=codex&tab=plugins" data-testid="plugins-account-link">
              Account plugins
            </Link>
          </Button>
        ) :
          kind === 'plugins' ? (
            <div className="flex items-center gap-2">
              <PluginCatalogue provider={provider} scope={scope} onInstalled={setKinds} />
              <AddOne
                title="Install plugin"
                what="Install a plugin named plugin@marketplace"
                placeholder="name@marketplace"
                testid="plugin-install"
                onAdd={(id) => act(`plugins:${id}`, () => sendCommand({ type: 'plugin.install', provider, ...wire, id }), 'Installed')}
              />
            </div>
          ) : (
            <AddOne
              title="Add marketplace"
              what="Add a plugin marketplace by owner/repo, git URL, or local path"
              placeholder="owner/repo, URL, or path"
              testid="marketplace-add"
              onAdd={(source) => act(`marketplaces:${source}`, () => sendCommand({ type: 'marketplace.add', provider, ...wire, source }), 'Added')}
            />
          );
        return (
          <SettingsGroup key={kind} title={KIND_NAME[kind]} actions={actions} data-testid={`extensions-${kind}`}>
            {items.length === 0 && <p className="p-3 text-sm text-t-tertiary">None</p>}
            {items.map((item) => {
              const key = `${kind}:${item.id}`;
              return (
                <div
                  key={key}
                  className={`flex items-center gap-2 px-3 py-2 sm:gap-3 ${kind === 'plugins' ? 'transition-colors hover:bg-surface-overlay/40' : ''}`}
                  data-testid={`extension-${kind}-${item.id}`}
                >
                  {kind === 'plugins' && !fixed && (
                    <Checkbox
                      aria-label={`${item.name} on`}
                      checked={item.enabled !== false}
                      disabled={busy !== null}
                      onCheckedChange={(c) => void toggle(item, c === true)}
                      data-testid={`plugin-enabled-${item.id}`}
                    />
                  )}
                  <KindIcon kind={kind === 'plugins' ? 'plugin' : 'marketplace'} className="hidden sm:flex" />
                  <div
                    className={`min-w-0 flex-1 ${kind === 'plugins' ? 'cursor-pointer' : ''}`}
                    {...(kind === 'plugins'
                      ? {
                          role: 'button',
                          tabIndex: 0,
                          'aria-label': `Open ${item.name}`,
                          onClick: () => setOpen(item.id),
                          onKeyDown: (e: KeyboardEvent) => {
                            if (e.key === 'Enter' || e.key === ' ') {
                              e.preventDefault();
                              setOpen(item.id);
                            }
                          },
                          'data-testid': `plugin-open-${item.id}`,
                        }
                      : {})}
                  >
                    <ExtensionSummary item={item} project={scope.kind === 'project'} busy={busy === key} />
                  </div>
                  {kind === 'plugins' && (
                    <>
                      <Button variant="ghost" size="sm" className="hidden sm:inline-flex" aria-label={`Open ${item.name}`} onClick={() => setOpen(item.id)} tabIndex={-1}>
                        <ChevronRight />
                      </Button>
                      <ChevronRight aria-hidden className="size-4 shrink-0 text-t-muted sm:hidden" />
                    </>
                  )}
                  {fixed ? (
                    <Badge variant={item.enabled === false ? 'outline' : 'secondary'} size="sm" data-testid={`extension-state-${item.id}`}>
                      {item.enabled === false ? 'Off' : 'On'}
                    </Badge>
                  ) : item.removable === false ? (
                    <Badge variant="secondary" size="sm" data-testid={`extension-fixed-${item.id}`}>
                      {item.marketplace === 'synced' ? 'Synced' : 'Built in'}
                    </Badge>
                  ) : (
                    // A plugin is removed from its own page on a phone; a marketplace has no page.
                    <Button variant="ghost" size="sm" className={kind === 'plugins' ? 'hidden sm:inline-flex' : undefined} aria-label={`Remove ${item.name}`} disabled={busy !== null} onClick={() => void remove(kind, item)} data-testid={`extension-remove-${item.id}`}>
                      <Trash2 />
                    </Button>
                  )}
                </div>
              );
            })}
          </SettingsGroup>
        );
      })}
    </div>
  );
}
