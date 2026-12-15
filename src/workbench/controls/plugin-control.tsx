'use client';

import { useCallback, useEffect, useState } from 'react';

import { ExtensionSummary } from '@/components/settings/extensions-panel';
import { Spinner } from '@/components/ui/spinner';
import { Switch } from '@/components/ui/switch';
import type { Provider, ExtensionItem, ExtensionKindList } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** One installed plugin of the chat's account, with the switch that turns it on or off. */
export function PluginControl({ provider, id, account }: { provider: Provider; id: string; account?: string }) {
  const [plugin, setPlugin] = useState<ExtensionItem | null | undefined>(undefined);
  const [problem, setProblem] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const read = useCallback(() => {
    sendCommand<{ kinds: ExtensionKindList[] }>({ type: 'extensions.list', provider, scope: 'account', profileId: account })
      .then((r) => {
        const items = r.kinds?.find((k) => k.kind === 'plugins')?.items ?? [];
        setPlugin(items.find((item) => item.id === id) ?? null);
        setProblem(null);
      })
      .catch((e: unknown) => setProblem(said(e)));
  }, [provider, id, account]);

  useEffect(() => {
    read();
    window.addEventListener('focus', read);
    return () => window.removeEventListener('focus', read);
  }, [read]);

  if (problem) return <p role="alert" className="text-sm text-danger">{problem}</p>;
  if (plugin === undefined) {
    return (
      <p className="flex items-center gap-2 text-sm text-t-tertiary">
        <Spinner /> Loading…
      </p>
    );
  }
  if (plugin === null) return <p className="text-sm text-t-tertiary">Not found</p>;

  const toggle = (on: boolean) => {
    setBusy(true);
    sendCommand({ type: 'plugin.set-enabled', provider, scope: 'account', profileId: account, id, enabled: on })
      .then(read, (e: unknown) => setProblem(said(e)))
      .finally(() => setBusy(false));
  };
  return (
    <div className="flex min-w-0 items-center gap-3">
      <div className="min-w-0 flex-1">
        <ExtensionSummary item={plugin} busy={busy} />
      </div>
      <Switch aria-label={plugin.name} checked={plugin.enabled !== false} disabled={busy} onCheckedChange={toggle} />
    </div>
  );
}
