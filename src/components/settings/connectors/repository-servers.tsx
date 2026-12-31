/**
 * "From the repository": the servers a project's own files define, for the
 * provider that reads the file. They are switched for Atelier's chats in this
 * project; the file stays as it is.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { GitBranch } from 'lucide-react';

import { Tile } from '@/components/settings/connectors/choice-card';
import { AccountChip, ConnectorIcon, RowSwitch } from '@/components/settings/connectors/parts';
import { NOT_SWITCHABLE } from '@/components/settings/mcp-servers-panel';
import { SettingsGroup } from '@/components/settings/section';
import { ReadFailed } from '@/components/ui/read-failed';
import { useToast } from '@/hooks/use-toast';
import type { RepositoryServer } from '@/workbench/connectors';
import { sendCommand } from '@/workbench/use-session';

const keyOf = (s: RepositoryServer) => `${s.provider} ${s.source} ${s.id}`;

/** `place` is the project's name. */
export function RepositoryServers({ projectId, place }: { projectId: string; place: string }) {
  const [servers, setServers] = useState<RepositoryServer[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const { toast } = useToast();

  const again = useCallback(() => setAttempt((n) => n + 1), []);
  useEffect(() => {
    let live = true;
    sendCommand<{ servers: RepositoryServer[] }>({ type: 'connectors.repository', projectId })
      .then((answer) => {
        if (!live) return;
        setServers(answer.servers);
        setUnread(null);
      })
      .catch((e: unknown) => live && setUnread(e instanceof Error ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [projectId, attempt]);
  // The files change in an editor, so they are read again when this window gets the focus back.
  useEffect(() => {
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  }, [again]);

  if (!servers) return unread !== null && <ReadFailed what="Couldn’t load the repository’s servers." why={unread} onRetry={again} />;
  if (servers.length === 0) return null;

  const draw = (server: RepositoryServer, on: boolean) => setServers((was) => was && was.map((s) => (keyOf(s) === keyOf(server) ? { ...s, on } : s)));
  const change = async (server: RepositoryServer, on: boolean) => {
    const { provider, source, id } = server;
    draw(server, on);
    try {
      await sendCommand({ type: 'connectors.repository.switch', projectId, provider, source, id, on });
    } catch (e) {
      draw(server, !on);
      toast({ title: 'Couldn’t change the server. Try again.', description: e instanceof Error ? e.message : String(e), variant: 'destructive' });
    }
  };

  return (
    <SettingsGroup title="From the repository" data-testid="repository-servers">
      {servers.map((s) => (
        <div key={keyOf(s)} className="flex min-h-14 items-center gap-3 px-3 py-2.5 [container:row/inline-size]" data-testid={`repository-server-${s.id}`}>
          {s.icon ? <ConnectorIcon icon={s.icon} /> : <Tile icon={GitBranch} />}
          <div className="flex min-w-0 flex-1 items-center gap-4">
            <div className="min-w-0 flex-1 row-wide:w-52 row-wide:flex-none">
              <p className="truncate text-sm font-medium text-t-primary">{s.name}</p>
              <p className="truncate text-xs text-t-muted">{s.file}</p>
            </div>
            <div className="flex min-w-0 flex-wrap items-center gap-1.5">
              {/* Every account of the provider reads the file. */}
              <AccountChip account={{ provider: s.provider, profileId: '', name: null }} />
            </div>
          </div>
          <RowSwitch
            label={`${s.name} in ${place}`}
            checked={s.on}
            why={s.switchable ? undefined : NOT_SWITCHABLE}
            onChange={(on) => void change(s, on)}
            testId={`repository-switch-${s.id}`}
          />
        </div>
      ))}
    </SettingsGroup>
  );
}
