/**
 * Settings > Updates: the provider CLIs and the other tools Atelier runs. Each
 * is one line with its version; the path it runs from opens under it.
 */
'use client';

import { useCallback, useEffect, useState, type ReactNode } from 'react';

import { ChevronDown, ExternalLink } from 'lucide-react';

import { SettingsGroup } from '@/components/settings/section';
import { SettingIcon } from '@/components/settings/setting-icon';
import { settingIcon } from '@/components/settings/setting-icons';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { request } from '@/lib/api';
import { useProviderUpdates } from '@/lib/provider-updates';
import { cn } from '@/lib/utils';
import { ProviderIcon } from '@/workbench/provider-icon';
import { CheckForUpdates, ProviderUpdateRow } from '@/workbench/provider-updates';

interface ToolStatus {
  /** The program's name. */
  tool: string;
  /** What to call it on the screen. */
  name: string;
  installUrl: string;
  requiredFor: string;
  found: boolean;
  path: string | null;
  version: string | null;
  ok: boolean;
  hint: string;
}

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function DependenciesSettings() {
  const [tools, setTools] = useState<ToolStatus[] | null>(null);
  const [unread, setUnread] = useState<string | null>(null);

  const updates = useProviderUpdates();

  const load = useCallback(async () => {
    try {
      const response = await request('/api/environment');
      if (!response.ok) throw new Error(await response.text());
      setTools((await response.json()) as ToolStatus[]);
      setUnread(null);
    } catch (e) {
      setUnread(said(e));
    }
  }, []);

  // An update moves the versions listed here.
  const installed = updates.rows.map((row) => row.installed).join(' ');
  useEffect(() => {
    void load();
  }, [installed, load]);

  if (!tools) {
    if (unread) return <ReadFailed what="Couldn’t load the installed tools." why={unread} onRetry={() => void load()} />;
    return (
      <SettingsGroup title="Provider CLIs">
        <p className="p-3 text-sm text-t-tertiary">Loading…</p>
      </SettingsGroup>
    );
  }
  const saved = () => {
    void load();
    void updates.reload();
  };
  const updateOf = (tool: ToolStatus) => updates.rows.find((row) => row.tool === tool.tool);
  const clis = tools.filter(updateOf);
  const others = tools.filter((tool) => !updateOf(tool));
  return (
    <>
      {clis.length > 0 && (
        <SettingsGroup
          title="Provider CLIs"
          actions={<CheckForUpdates checking={updates.checking} failed={updates.failed} onCheck={() => void updates.check()} />}
        >
          {clis.map((tool) => {
            const update = updateOf(tool)!;
            return (
              <Tool key={tool.tool} tool={tool} icon={<ProviderIcon provider={update.provider} className="size-4" />} onSaved={saved}>
                {update.found && (
                  <ProviderUpdateRow
                    row={update}
                    refused={updates.refused[update.provider]}
                    onUpdate={() => void updates.start(update.provider)}
                    onSkip={(version) => void updates.skip(update.provider, version)}
                  />
                )}
              </Tool>
            );
          })}
        </SettingsGroup>
      )}
      {others.length > 0 && (
        <SettingsGroup title="Other tools">
          {others.map((tool) => (
            <Tool key={tool.tool} tool={tool} icon={<SettingIcon name={settingIcon(tool.name) ? tool.name : 'Other tools'} />} onSaved={saved} />
          ))}
        </SettingsGroup>
      )}
    </>
  );
}

/** One tool: its name and version, what it needs from the user, and its path when opened. */
function Tool({ tool, icon, onSaved, children }: { tool: ToolStatus; icon: ReactNode; onSaved: () => void; children?: ReactNode }) {
  const [open, setOpen] = useState(false);
  const [path, setPath] = useState(tool.path ?? '');
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  useEffect(() => setPath(tool.path ?? ''), [tool.path]);
  const changed = path.trim() !== (tool.path ?? '');

  const save = async () => {
    setBusy(true);
    setRefused(null);
    try {
      const response = await request(`/api/environment/${tool.tool}`, {
        method: 'PUT',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ path: path.trim() || null }),
      });
      if (!response.ok) throw new Error(((await response.json()) as { error?: string }).error);
      onSaved();
    } catch (e) {
      setRefused(said(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Collapsible open={open} onOpenChange={setOpen} data-setting data-testid={`tool-${tool.tool}`} className="px-3 py-2.5">
      <CollapsibleTrigger className="flex w-full items-center gap-3 rounded-md text-left" aria-label={`${tool.name} details`}>
        <span className="shrink-0" aria-hidden="true">
          {icon}
        </span>
        <span className="min-w-0 flex-1 truncate text-sm font-medium text-t-secondary">{tool.name}</span>
        <span className={cn('min-w-0 truncate text-xs tabular-nums', tool.found ? 'text-t-muted' : 'text-danger')}>
          {tool.version ?? (tool.found ? 'Installed' : 'Not found')}
        </span>
        <ChevronDown aria-hidden="true" className={cn('size-4 shrink-0 text-t-muted transition-transform', open && 'rotate-180')} />
      </CollapsibleTrigger>
      <div className="pl-7">
        {!tool.found && <p className="mt-1 text-xs text-danger">{tool.hint}</p>}
        {children}
        <CollapsibleContent className="mt-2 space-y-2">
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-t-muted">
            <span>Used for {tool.requiredFor}</span>
            <Button variant="primary" mode="link" underline="solid" size="sm" asChild>
              <a href={tool.installUrl} target="_blank" rel="noreferrer">
                Install guide <ExternalLink className="size-3" />
              </a>
            </Button>
          </div>
          <form
            className="flex gap-2"
            onSubmit={(event) => {
              event.preventDefault();
              if (changed) void save();
            }}
          >
            <Input
              tail
              containerClassName="flex-1"
              className="font-mono text-xs placeholder:font-sans"
              aria-label={`${tool.name} path`}
              value={path}
              placeholder="Search PATH automatically"
              onChange={(e) => setPath(e.target.value)}
            />
            <Button type="submit" size="sm" variant="outline" disabled={busy || !changed}>
              Save
            </Button>
          </form>
          {refused && (
            <p role="alert" className="text-xs text-danger">
              Couldn’t save the path. {refused}
            </p>
          )}
        </CollapsibleContent>
      </div>
    </Collapsible>
  );
}
