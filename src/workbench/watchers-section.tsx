'use client';

/**
 * The chat's watchers in its details (docs/designs/ledgers-and-watchers.md,
 * How it looks): side agents the app runs on this chat's events, on an
 * interval and after a number of tool calls. Each row says how it stands,
 * when it last ran and how many warnings it raised, with Pause or Resume,
 * Run now and Open; Open lists its runs and what each found.
 */

import { useCallback, useEffect, useState } from 'react';

import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Spinner } from '@/components/ui/spinner';
import { request } from '@/lib/api';

export type WatcherRow = {
  id: string;
  name: string;
  status: 'idle' | 'checking' | 'warned' | 'error';
  lastRun: string | null;
  warnings: number;
  paused: boolean;
};

export type WatcherRun = {
  at: string;
  trigger: string;
  chat?: string | null;
  status?: string;
  warnings?: { entry?: number | null; topic?: string | null; text: string }[];
  drift?: { charter: string; text: string }[];
  entries?: { topic: string; id: number }[];
  error?: string | null;
};

const STATUS: Record<WatcherRow['status'], string> = {
  idle: 'Idle',
  checking: 'Checking',
  warned: 'Warned',
  error: 'Error',
};

const TRIGGER: Record<string, string> = {
  interval: 'Interval',
  'tool-calls': 'Tool calls',
  manual: 'Run now',
  'turn-end': 'Turn end',
  dispatch: 'Worker start',
  'worker-report': 'Worker report',
  compaction: 'Compaction',
};

/** "just now", "5 min ago", "3 h ago", "2 d ago". */
export function since(at: string, now = Date.now()): string {
  const seconds = Math.max(0, Math.round((now - Date.parse(at)) / 1000));
  if (!Number.isFinite(seconds)) return '';
  if (seconds < 60) return 'just now';
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h ago`;
  return `${Math.floor(seconds / 86400)} d ago`;
}

export function WatchersList({
  watchers,
  onPause,
  onResume,
  onRun,
  onOpen,
  onAdd,
}: {
  watchers: WatcherRow[];
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onRun: (id: string) => void;
  onOpen: (id: string) => void;
  onAdd?: () => void;
}) {
  if (watchers.length === 0) {
    return (
      <div className="flex flex-wrap items-center gap-2 text-sm text-muted-foreground">
        <span>No watchers</span>
        <Button variant="outline" size="sm" onClick={() => onAdd?.()}>
          Add watcher
        </Button>
      </div>
    );
  }
  return (
    <ul className="flex flex-col gap-1.5" data-testid="watchers-list">
      {watchers.map((row) => (
        <li key={row.id} aria-label={row.name} className="flex min-w-0 flex-col gap-1 rounded-md px-1.5 py-1 hover:bg-muted/50">
          <div className="flex min-w-0 items-center gap-2 text-sm">
            <span className="min-w-0 flex-1 truncate">{row.name}</span>
            <span className="flex shrink-0 items-center gap-1 text-xs text-muted-foreground">
              {row.status === 'checking' && !row.paused && <Spinner className="size-3" />}
              {row.paused ? 'Paused' : STATUS[row.status] ?? 'Idle'}
            </span>
          </div>
          <div className="flex min-w-0 flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
            <span>{row.lastRun ? since(row.lastRun) : 'Not run yet'}</span>
            {row.warnings > 0 && (
              <span className={row.status === 'warned' ? 'text-warning' : undefined}>
                {row.warnings === 1 ? '1 warning' : `${row.warnings} warnings`}
              </span>
            )}
          </div>
          <div className="flex flex-wrap gap-1">
            {row.paused ? (
              <Button variant="ghost" size="xs" onClick={() => onResume(row.id)}>
                Resume
              </Button>
            ) : (
              <Button variant="ghost" size="xs" onClick={() => onPause(row.id)}>
                Pause
              </Button>
            )}
            <Button variant="ghost" size="xs" onClick={() => onRun(row.id)}>
              Run now
            </Button>
            <Button variant="ghost" size="xs" onClick={() => onOpen(row.id)}>
              Open
            </Button>
          </div>
        </li>
      ))}
    </ul>
  );
}

/** One watcher's runs, newest first. */
export function WatcherRuns({ runs, onClose }: { runs: WatcherRun[]; onClose: () => void }) {
  return (
    <div className="flex flex-col gap-1.5 rounded-md border border-border/60 p-2" data-testid="watcher-runs">
      <div className="flex items-center justify-between gap-2 text-xs font-medium">
        <span>Runs</span>
        <Button variant="ghost" size="xs" onClick={onClose}>
          Close
        </Button>
      </div>
      {runs.length === 0 && <p className="text-xs text-muted-foreground">No runs</p>}
      <ul className="flex flex-col gap-1.5">
        {runs.map((run, index) => (
          <li key={`${run.at}-${index}`} className="flex min-w-0 flex-col gap-0.5 text-xs">
            <div className="flex flex-wrap gap-x-2 text-muted-foreground">
              <span>{since(run.at)}</span>
              <span>{TRIGGER[run.trigger] ?? run.trigger}</span>
            </div>
            {run.error && <p className="break-words text-danger">{run.error}</p>}
            {(run.warnings ?? []).map((warning, n) => (
              <p key={`w${n}`} className="break-words">
                {warning.entry != null && <span className="font-medium">#{warning.entry} </span>}
                {warning.text}
              </p>
            ))}
            {(run.drift ?? []).map((drift, n) => (
              <p key={`d${n}`} className="break-words">
                <span className="font-medium">{drift.charter}: </span>
                {drift.text}
              </p>
            ))}
            {(run.entries ?? []).length > 0 && (
              <p className="text-muted-foreground">
                Recorded {(run.entries ?? []).map((entry) => `#${entry.id}`).join(', ')}
              </p>
            )}
            {!run.error && !(run.warnings ?? []).length && !(run.drift ?? []).length && !(run.entries ?? []).length && (
              <p className="text-muted-foreground">Nothing found</p>
            )}
          </li>
        ))}
      </ul>
    </div>
  );
}

async function ask<T>(body: Record<string, unknown>): Promise<T | null> {
  try {
    const res = await request('/api/workbench/watchers', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

/** The watchers of chat `sessionId`, read every five seconds while shown. */
export function WatchersSection({ sessionId }: { sessionId: string }) {
  const [watchers, setWatchers] = useState<WatcherRow[]>([]);
  const [presets, setPresets] = useState<{ id: string; name: string }[]>([]);
  const [opened, setOpened] = useState<string | null>(null);
  const [runs, setRuns] = useState<WatcherRun[]>([]);
  const [menu, setMenu] = useState(false);

  const load = useCallback(async () => {
    const answer = await ask<{ watchers: WatcherRow[] }>({ action: 'list', session: sessionId });
    if (answer) setWatchers(answer.watchers ?? []);
  }, [sessionId]);

  const loadRuns = useCallback(async (watcher: string) => {
    const answer = await ask<{ runs: WatcherRun[] }>({ action: 'runs', session: sessionId, watcher });
    if (answer) setRuns([...(answer.runs ?? [])].reverse());
  }, [sessionId]);

  useEffect(() => {
    if (!sessionId) return;
    void load();
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [sessionId, load]);

  useEffect(() => {
    if (!opened) return;
    void loadRuns(opened);
    const timer = setInterval(() => void loadRuns(opened), 5000);
    return () => clearInterval(timer);
  }, [opened, loadRuns]);

  useEffect(() => {
    setOpened(null);
    setRuns([]);
  }, [sessionId]);

  const act = useCallback(
    async (action: string, watcher: string) => {
      await ask({ action, session: sessionId, watcher });
      await load();
    },
    [sessionId, load],
  );

  const openMenu = useCallback(async () => {
    const answer = await ask<{ presets: { id: string; name: string }[] }>({ action: 'presets', session: sessionId });
    setPresets(answer?.presets ?? []);
    setMenu(true);
  }, [sessionId]);

  const add = useCallback(
    async (preset: string) => {
      setMenu(false);
      await ask({ action: 'add', session: sessionId, preset });
      await load();
    },
    [sessionId, load],
  );

  const offered = presets.filter((preset) => !watchers.some((row) => row.id === preset.id));

  return (
    <div className="flex flex-col gap-1.5">
      <WatchersList
        watchers={watchers}
        onPause={(id) => void act('pause', id)}
        onResume={(id) => void act('resume', id)}
        onRun={(id) => void act('run', id)}
        onOpen={(id) => setOpened((was) => (was === id ? null : id))}
        onAdd={() => void openMenu()}
      />
      {opened && <WatcherRuns runs={runs} onClose={() => setOpened(null)} />}
      <DropdownMenu open={menu} onOpenChange={(next) => (next ? void openMenu() : setMenu(false))}>
        {watchers.length > 0 ? (
          <DropdownMenuTrigger asChild>
            <Button variant="outline" size="sm" className="self-start">
              Add watcher
            </Button>
          </DropdownMenuTrigger>
        ) : (
          // The empty list draws its own button; the menu hangs off this anchor.
          <DropdownMenuTrigger asChild>
            <span aria-hidden className="h-0 w-0" />
          </DropdownMenuTrigger>
        )}
        <DropdownMenuContent align="start">
          {offered.length === 0 && <DropdownMenuItem disabled>No more watchers</DropdownMenuItem>}
          {offered.map((preset) => (
            <DropdownMenuItem key={preset.id} onSelect={() => void add(preset.id)}>
              {preset.name}
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>
    </div>
  );
}
