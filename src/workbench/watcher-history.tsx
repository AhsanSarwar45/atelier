'use client';

/**
 * A watcher's whole history, opened from its card the way a subagent's
 * conversation is: every run, oldest at the top and newest at the bottom as
 * in a chat, with when and why it ran, what it cost and what it raised. Runs
 * are drawn by the same virtualizer as the chat, and older ones are read a
 * page at a time as the user scrolls up (the `runs` action of
 * server/src/routes/workbench/watchers.rs).
 */
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

import { useVirtualizer } from '@tanstack/react-virtual';
import { Eye, X } from 'lucide-react';

import { MarkdownBody } from '@/components/markdown-body';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Overlay, overlayPanel } from '@/components/ui/overlay';
import { Panel } from '@/components/ui/panel';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';

/** One run as the server keeps it: its result, with when and why it ran. */
export interface WatcherRun {
  seq: number;
  at: string;
  trigger: string;
  chat: string;
  status: string;
  /** In dollars; `null` when the provider did not state it. */
  cost?: number | null;
  error?: string;
  warnings?: { entry: number; topic?: string; text: string }[];
  drift?: { asked: string; text: string }[];
  concerns?: { quote?: string; text: string }[];
  asks?: string[];
  entries?: { type?: string; title?: string }[];
}

interface Page {
  runs: WatcherRun[];
  older: number | null;
}

const TRIGGERS: Record<string, string> = {
  'turn-end': 'Turn end',
  'worker-report': 'Worker report',
  compaction: 'Compaction',
  stopped: 'Stopped',
  interval: 'Timer',
  timer: 'Timer',
  'tool-calls': 'Tool calls',
  manual: 'Run now',
};

const STATUSES: Record<string, { label: string; variant: 'secondary' | 'warning' | 'destructive' | 'success' }> = {
  warned: { label: 'Raised notes', variant: 'warning' },
  quiet: { label: 'Nothing to say', variant: 'secondary' },
  ok: { label: 'Done', variant: 'success' },
  error: { label: 'Failed', variant: 'destructive' },
  unavailable: { label: 'Account unavailable', variant: 'secondary' },
  stopped: { label: 'Stopped', variant: 'secondary' },
};

const plainly = (word: string): string => {
  const words = word.replace(/[_-]+/g, ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
};

/** A quote as Markdown: every line of it quoted, so it stays one quote. */
const quoted = (text: string): string =>
  text
    .trim()
    .split('\n')
    .map((line) => (line.trim() ? `> ${line}` : '>'))
    .join('\n');

/** What one note is about, as a quote, then its objection: the chat's own layout. */
const note = (about: string | undefined, text: string): string =>
  about && about.trim() ? `${quoted(about)}\n\n${text.trim()}` : text.trim();

/** Everything a run raised, as the notes the chat was sent. */
export function runNotes(run: WatcherRun): string[] {
  return [
    ...(run.warnings ?? []).map((w) => note(w.topic ? `Repeats #${w.entry} (${w.topic})` : `Repeats #${w.entry}`, w.text)),
    ...(run.drift ?? []).map((d) => note(d.asked ? `Asked: ${d.asked}` : undefined, d.text)),
    ...(run.concerns ?? []).map((c) => note(c.quote, c.text)),
    ...(run.asks ?? []).map((a) => `Question: ${a}`),
  ].filter((text) => text.length > 0);
}

const when = (at: string): string => {
  const date = new Date(at);
  return Number.isNaN(date.getTime())
    ? at
    : date.toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
};

function RunRow({ run }: { run: WatcherRun }) {
  const status = STATUSES[run.status] ?? { label: plainly(run.status), variant: 'secondary' as const };
  const notes = runNotes(run);
  const entries = run.entries ?? [];
  return (
    <article data-testid="watcher-history-run" data-seq={run.seq} className="border-b border-border/40 px-4 py-3">
      <header className="flex flex-wrap items-center gap-x-2 gap-y-1 text-[11px] text-muted-foreground">
        <span className="font-medium text-foreground">{TRIGGERS[run.trigger] ?? plainly(run.trigger)}</span>
        <span aria-hidden="true">·</span>
        <time dateTime={run.at}>{when(run.at)}</time>
        {(run.cost === null || (run.cost ?? 0) > 0) && (
          <>
            <span aria-hidden="true">·</span>
            {run.cost ? <span className="font-mono">${run.cost.toFixed(2)}</span> : <span>Cost unknown</span>}
          </>
        )}
        <Badge variant={status.variant} appearance="light" size="xs" className="ml-auto shrink-0">
          {status.label}
        </Badge>
      </header>
      {run.error && <p className="mt-1.5 text-xs text-destructive">{run.error}</p>}
      {notes.length > 0 && (
        <div className="mt-2 space-y-2">
          {notes.map((text, index) => (
            <Panel key={index} tone="frame" className="text-left">
              <MarkdownBody className="text-sm">{text}</MarkdownBody>
            </Panel>
          ))}
        </div>
      )}
      {entries.length > 0 && (
        <ul className="mt-2 list-disc space-y-0.5 pl-5 text-xs text-foreground">
          {entries.map((entry, index) => (
            <li key={index}>
              {entry.type && <span className="text-muted-foreground">{entry.type}: </span>}
              {entry.title ?? ''}
            </li>
          ))}
        </ul>
      )}
    </article>
  );
}

async function readPage(sessionId: string, watcher: string, before: number | null): Promise<Page> {
  const res = await request('/api/workbench/watchers', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(before === null ? { action: 'runs', session: sessionId, watcher } : { action: 'runs', session: sessionId, watcher, before }),
  });
  if (!res.ok) throw new Error("Couldn't load this watcher's history");
  const page = (await res.json()) as Partial<Page>;
  return { runs: page.runs ?? [], older: page.older ?? null };
}

export function WatcherHistory({
  sessionId,
  watcher,
  open,
  onOpenChange,
}: {
  sessionId: string;
  watcher: { id: string; name: string };
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  if (!open) return null;
  return <HistoryPanel key={`${sessionId}/${watcher.id}`} sessionId={sessionId} watcher={watcher} onClose={() => onOpenChange(false)} />;
}

function HistoryPanel({ sessionId, watcher, onClose }: { sessionId: string; watcher: { id: string; name: string }; onClose: () => void }) {
  // Oldest first, as a chat reads; the server sends each page newest first.
  const [runs, setRuns] = useState<WatcherRun[]>([]);
  const [older, setOlder] = useState<number | null>(null);
  const [state, setState] = useState<'loading' | 'ready' | 'failed'>('loading');
  const [loadingOlder, setLoadingOlder] = useState(false);
  const busy = useRef(false);
  const pane = useRef<HTMLDivElement>(null);
  const getItemKey = useCallback((index: number) => runs[index]!.seq, [runs]);

  const virtual = useVirtualizer({
    count: runs.length,
    getScrollElement: () => pane.current,
    estimateSize: () => 96,
    getItemKey,
    // Preserve the run and its offset when older pages arrive.
    anchorTo: 'end',
    scrollEndThreshold: -1,
    overscan: 8,
    // Before the pane is measured, a screenful is drawn rather than nothing.
    initialRect: { width: 720, height: 640 },
  });
  // Correct height estimates above the viewport in both scroll directions.
  virtual.shouldAdjustScrollPositionOnItemSizeChange = (item, _delta, instance) => {
    const top = instance.scrollOffset ?? 0;
    return instance.itemSizeCache.has(item.key) ? item.end <= top : item.start < top;
  };

  useEffect(() => {
    let live = true;
    readPage(sessionId, watcher.id, null)
      .then((page) => {
        if (!live) return;
        setRuns([...page.runs].reverse());
        setOlder(page.older);
        setState('ready');
      })
      .catch(() => live && setState('failed'));
    return () => {
      live = false;
    };
  }, [sessionId, watcher.id]);

  // Opens at the newest run, at the bottom.
  useLayoutEffect(() => {
    if (state === 'ready' && runs.length > 0) virtual.scrollToIndex(runs.length - 1, { align: 'end' });
    // Only once the first page has arrived.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [state]);

  const loadOlder = useCallback(async () => {
    if (busy.current || older === null) return;
    busy.current = true;
    setLoadingOlder(true);
    try {
      const page = await readPage(sessionId, watcher.id, older);
      setRuns((now) => [...[...page.runs].reverse(), ...now]);
      setOlder(page.older);
    } catch {
      // Left as it was; scrolling up again tries again.
    } finally {
      busy.current = false;
      setLoadingOlder(false);
    }
  }, [older, sessionId, watcher.id]);

  return (
    <Overlay testId="watcher-history" label={`${watcher.name} history`} onClose={onClose}>
      <Panel tone="overlay" inset="none" className={cn(overlayPanel, 'max-w-3xl sm:h-[85vh]')}>
        <header className="flex items-center gap-3 border-b border-border/60 px-4 py-3">
          <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-muted/60 text-muted-foreground">
            <Eye className="h-4 w-4" aria-hidden="true" />
          </span>
          <div className="min-w-0 flex-1">
            <div className="text-[10px] font-medium uppercase tracking-wide text-muted-foreground">Watcher history</div>
            <h2 className="truncate text-sm font-semibold text-foreground">{watcher.name}</h2>
          </div>
          <Button size="sm" mode="icon" variant="ghost" aria-label="Close" onClick={onClose}>
            <X className="h-4 w-4" aria-hidden="true" />
          </Button>
        </header>
        <div
          ref={pane}
          data-testid="watcher-history-scroll"
          data-can-load-older={older !== null}
          className="relative min-h-0 flex-1 overflow-y-auto [overflow-anchor:none]"
          onScroll={(event) => {
            if (event.currentTarget.scrollTop <= 32) void loadOlder();
          }}
        >
          {loadingOlder && <div role="status" className="pointer-events-none absolute inset-x-0 top-0 z-10 bg-background text-center text-[11px] text-muted-foreground">Loading older runs…</div>}
          {state === 'loading' && (
            <p role="status" className="p-4 text-xs text-muted-foreground">
              Loading…
            </p>
          )}
          {state === 'failed' && (
            <p role="alert" className="p-4 text-xs text-destructive">
              {"Couldn't load this watcher's history"}
            </p>
          )}
          {state === 'ready' && runs.length === 0 && <p className="p-4 text-xs text-muted-foreground">Not run yet</p>}
          {runs.length > 0 && (
            <div className="relative w-full" style={{ height: virtual.getTotalSize() }}>
              {virtual.getVirtualItems().map((item) => (
                <div
                  key={item.key}
                  data-index={item.index}
                  ref={virtual.measureElement}
                  className="absolute left-0 top-0 w-full"
                  style={{ transform: `translateY(${item.start}px)` }}
                >
                  <RunRow run={runs[item.index]!} />
                </div>
              ))}
            </div>
          )}
        </div>
      </Panel>
    </Overlay>
  );
}
