/**
 * The plugin a chat's widget names, for the chat's account: installed here
 * when the account does not have it, then switched on and off. The row opens
 * the plugin's page, as its row in Settings does.
 */
'use client';

import { useCallback, useEffect, useMemo, useState, type ReactNode } from 'react';

import { Download } from 'lucide-react';

import { OpenRow, RowSwitch } from '@/components/settings/connectors/parts';
import { ExtensionSummary, REFRESH_EVERY_MS } from '@/components/settings/extensions-panel';
import { ItemDialog } from '@/components/settings/item-page';
import { KindIcon } from '@/components/settings/kind-icon';
import { installOffered } from '@/components/settings/plugin-catalogue';
import { PluginPage, type PluginSummary } from '@/components/settings/plugin-page';
import { wireScope, type Scope } from '@/components/settings/provider-settings-api';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { toast } from '@/hooks/use-toast';
import type { ExtensionItem, ExtensionKindList, ExtensionList, OfferedPlugin, PluginCatalogue, Provider } from '@/workbench/protocol';
import { changes, onChange } from '@/workbench/synced';
import { sendCommand } from '@/workbench/use-session';

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The plugin as the account has it, or as a marketplace offers it. */
interface Found {
  installed?: ExtensionItem;
  offered?: OfferedPlugin;
  /** The provider is still fetching its catalogue. */
  refreshing: boolean;
}

export function PluginControl({ provider, id, account }: { provider: Provider; id: string; account?: string }) {
  const scope = useMemo<Scope>(() => ({ kind: 'account', profileId: account }), [account]);
  const [found, setFound] = useState<Found | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [open, setOpen] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const again = useCallback(() => setAttempt((n) => n + 1), []);

  const installedIn = useCallback((kinds: ExtensionKindList[]) => kinds.find((k) => k.kind === 'plugins')?.items.find((item) => item.id === id), [id]);

  useEffect(() => {
    let live = true;
    const read = async (): Promise<Found> => {
      const where = { provider, ...wireScope(scope) };
      const list = await sendCommand<ExtensionList>({ type: 'extensions.list', ...where });
      const installed = installedIn(list.kinds);
      if (installed) return { installed, refreshing: false };
      const catalogue = await sendCommand<PluginCatalogue>({ type: 'plugin.catalogue', ...where });
      return { offered: catalogue.entries.find((entry) => entry.id === id), refreshing: catalogue.refreshing === true };
    };
    read()
      .then((now) => {
        if (!live) return;
        setFound(now);
        setUnread(null);
      })
      .catch((e: unknown) => live && setUnread(said(e)));
    return () => {
      live = false;
    };
  }, [provider, scope, id, installedIn, attempt]);

  useEffect(() => onChange(changes.plugins(provider), again), [provider, again]);
  useEffect(() => {
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  }, [again]);

  // Asked again until the provider has its catalogue.
  const waits = found?.refreshing && !found.offered;
  useEffect(() => {
    if (!waits) return;
    const timer = setTimeout(again, REFRESH_EVERY_MS);
    return () => clearTimeout(timer);
  }, [waits, attempt, again]);

  const act = async (failed: string, run: () => Promise<{ kinds: ExtensionKindList[]; ok?: boolean; output?: string }>) => {
    setBusy(true);
    try {
      const answer = await run();
      const installed = installedIn(answer.kinds);
      if (answer.ok === false) toast({ title: failed, description: answer.output, variant: 'destructive' });
      else if (installed) setFound({ installed, refreshing: false });
      else again();
    } catch (e) {
      toast({ title: failed, description: said(e), variant: 'destructive' });
    } finally {
      setBusy(false);
    }
  };

  if (unread) return <ReadFailed what="Couldn’t load the plugin." why={unread} onRetry={again} />;
  if (!found) return <Spinner label="Loading…" size="sm" />;
  const { installed, offered } = found;

  if (installed) {
    const toggle = (enabled: boolean) => act('Couldn’t change the plugin. Try again.', () => sendCommand({ type: 'plugin.set-enabled', provider, ...wireScope(scope), id, enabled }));
    const control = <RowSwitch label={`${installed.name} on`} checked={installed.enabled !== false} disabled={busy} onChange={(on) => void toggle(on)} testId={`plugin-control-on-${id}`} />;
    return (
      <Shown provider={provider} scope={scope} summary={installed} open={open} onOpen={setOpen} control={control}>
        <ExtensionSummary item={installed} busy={busy} />
      </Shown>
    );
  }
  if (offered) {
    const install = () => act('Couldn’t install the plugin. Try again.', () => installOffered(provider, scope, offered));
    const control = (
      <Button size="sm" className="relative shrink-0 max-md:min-h-11" loading={busy} aria-label={`Install ${offered.title}`} onClick={() => void install()} data-testid={`plugin-control-install-${id}`}>
        {!busy && <Download />} Install
      </Button>
    );
    return (
      <Shown provider={provider} scope={scope} summary={offered} open={open} onOpen={setOpen} control={control}>
        <p className="truncate text-sm font-medium text-t-primary">{offered.title}</p>
        {offered.description && <p className="line-clamp-2 text-xs text-t-muted">{offered.description}</p>}
      </Shown>
    );
  }
  return waits ? <Spinner label="Updating the plugin catalogue…" size="sm" /> : <p className="text-sm text-t-tertiary">Not found</p>;
}

/** The row, and the page it opens. Both have the plugin's one control. */
function Shown({
  provider,
  scope,
  summary,
  open,
  onOpen,
  control,
  children,
}: {
  provider: Provider;
  scope: Scope;
  summary: PluginSummary;
  open: boolean;
  onOpen: (open: boolean) => void;
  control: ReactNode;
  children: ReactNode;
}) {
  const name = summary.title ?? summary.name;
  return (
    <Panel inset="none" data-testid="plugin-control">
      <OpenRow label={`Open ${name}`} onOpen={() => onOpen(true)} action={control}>
        <KindIcon kind="plugin" />
        <div className="min-w-0 flex-1">{children}</div>
      </OpenRow>
      <ItemDialog open={open} onClose={() => onOpen(false)} title={name} testId="plugin-dialog">
        <PluginPage provider={provider} scope={scope} summary={summary} wide={false} actions={control} />
      </ItemDialog>
    </Panel>
  );
}
