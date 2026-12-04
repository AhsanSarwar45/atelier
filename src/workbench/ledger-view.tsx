'use client';

/**
 * The Ledger view of a chat's details (docs/designs/ledgers-and-watchers.md,
 * How it looks): the entries of the chat's topics, filtered by type, each
 * linking to the chat it came from, then topics it may want.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import { Ban, BookOpen, FlaskConical, Gauge, Loader, MessageSquare, Scale, type LucideIcon } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { Tooltip } from '@/components/ui/tooltip';
import { addressWith } from '@/lib/address';
import { request } from '@/lib/api';

export type LedgerEntry = {
  id: number;
  topic?: string;
  type: 'tried' | 'measured' | 'decided' | 'researched' | 'ruled-out' | 'in-progress';
  status: string;
  title: string;
  chat: string | null;
  chatTitle: string | null;
  review: boolean;
};

export type TopicSuggestion = { slug: string; name?: string };

const TYPES: { value: 'all' | LedgerEntry['type']; label: string }[] = [
  { value: 'all', label: 'All' },
  { value: 'tried', label: 'Tried' },
  { value: 'measured', label: 'Measured' },
  { value: 'decided', label: 'Decided' },
  { value: 'researched', label: 'Researched' },
  { value: 'ruled-out', label: 'Ruled out' },
  { value: 'in-progress', label: 'In progress' },
];

/** Each type's mark, so a list of entries reads at a glance. */
const TYPE_ICON: Record<LedgerEntry['type'], LucideIcon> = {
  tried: FlaskConical,
  measured: Gauge,
  decided: Scale,
  researched: BookOpen,
  'ruled-out': Ban,
  'in-progress': Loader,
};

/** How loudly a status is drawn: settled is good, a gap in the evidence asks for attention. */
function statusVariant(status: string): 'success' | 'warning' | 'destructive' | 'secondary' {
  if (status === 'settled') return 'success';
  if (['unexplained', 'weak', 'noisy', 'unreproducible', 'unsourced', 'stale'].includes(status)) return 'warning';
  if (status === 'contested') return 'destructive';
  return 'secondary';
}

const capital = (word: string) => (word ? word[0]!.toUpperCase() + word.slice(1).replace(/-/g, ' ') : word);

function chatHref(chat: string): string {
  const search = typeof window === 'undefined' ? '' : window.location.search;
  return addressWith(new URLSearchParams(search), { tab: 'chat', chat, message: null });
}

/** A ledger's entries, filtered by type, each linking to the chat it came from. */
export function LedgerEntries({
  entries,
  onOpenChat,
  loading = false,
}: {
  entries: LedgerEntry[];
  onOpenChat: (chat: string) => void;
  /** True until the first read arrives, so an empty list is not shown as "No entries". */
  loading?: boolean;
}) {
  const [type, setType] = useState<string>('all');
  const shown = useMemo(() => (type === 'all' ? entries : entries.filter((e) => e.type === type)), [entries, type]);
  return (
    <>
      <ToggleGroup
        type="single"
        aria-label="Type"
        size="2xs"
        value={type}
        onValueChange={(next) => setType(next || 'all')}
        className="flex flex-wrap justify-start"
      >
        {TYPES.map((t) => (
          <ToggleGroupItem key={t.value} value={t.value}>
            {t.label}
          </ToggleGroupItem>
        ))}
      </ToggleGroup>

      {loading ? (
        <p role="status" className="text-sm text-muted-foreground">
          Loading…
        </p>
      ) : shown.length === 0 ? (
        <p className="text-sm text-muted-foreground">No entries</p>
      ) : (
        <ul aria-label="Entries" className="flex min-w-0 flex-col gap-1.5">
          {shown.map((entry) => {
            const Mark = TYPE_ICON[entry.type] ?? FlaskConical;
            return (
              <Panel
                asChild
                key={`${entry.topic ?? ''}-${entry.id}`}
                inset="sm"
                className="flex min-w-0 flex-col gap-1 text-xs"
              >
                <li aria-label={entry.title} data-testid="ledger-entry">
                  <div className="flex min-w-0 items-center gap-1.5">
                    <Tooltip label={capital(entry.type)}>
                      <span data-slot="ledger-type-icon" className="flex shrink-0 items-center text-muted-foreground">
                        <Mark className="h-3.5 w-3.5" aria-label={capital(entry.type)} />
                      </span>
                    </Tooltip>
                    <span className="shrink-0 font-mono text-[11px] text-muted-foreground">#{entry.id}</span>
                    <Tooltip label={entry.title}>
                      <span data-truncate className="min-w-0 flex-1 truncate">
                        {entry.title}
                      </span>
                    </Tooltip>
                  </div>
                  <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                    <span data-slot="ledger-status" className="flex shrink-0">
                      <Badge size="xs" variant={statusVariant(entry.status)}>
                        {capital(entry.status)}
                      </Badge>
                    </span>
                    {entry.review && (
                      <Badge size="xs" variant="warning">
                        Needs review
                      </Badge>
                    )}
                    {entry.chat && (
                      <a
                        href={chatHref(entry.chat)}
                        className="flex min-w-0 items-center gap-1 text-muted-foreground underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                        onClick={(event) => {
                          event.preventDefault();
                          onOpenChat(entry.chat!);
                        }}
                      >
                        <MessageSquare className="h-3 w-3 shrink-0" aria-hidden="true" />
                        <span className="min-w-0 truncate">{entry.chatTitle || 'Chat'}</span>
                      </a>
                    )}
                  </div>
                </li>
              </Panel>
            );
          })}
        </ul>
      )}
    </>
  );
}

export function LedgerView({
  entries,
  onOpenChat,
  suggestions = [],
  onAttach,
  loading = false,
  failed = false,
  onRetry,
  topicName,
  onAllTopics,
}: {
  entries: LedgerEntry[];
  onOpenChat: (chat: string) => void;
  suggestions?: TopicSuggestion[];
  onAttach?: (slug: string) => void;
  /** True until the first read arrives. */
  loading?: boolean;
  /** True when the first read failed, so there is nothing to show. */
  failed?: boolean;
  onRetry?: () => void;
  /** The topic the entries are narrowed to, when a topic chip opened the view. */
  topicName?: string | null;
  /** Back to the entries of every topic of the chat. */
  onAllTopics?: () => void;
}) {
  if (failed) {
    return (
      <div data-testid="ledger-view" className="flex min-w-0 flex-col items-start gap-2 px-3 py-2">
        <p role="alert" className="text-sm text-muted-foreground">
          {"Couldn't load the ledger"}
        </p>
        {onRetry && (
          <Button variant="outline" size="xs" onClick={onRetry}>
            Retry
          </Button>
        )}
      </div>
    );
  }
  return (
    <div data-testid="ledger-view" className="flex min-w-0 flex-col gap-3 px-3 py-2">
      {topicName && (
        <div className="flex min-w-0 items-center gap-2">
          <h2 data-testid="ledger-topic" className="min-w-0 flex-1 truncate text-sm font-medium">
            {topicName}
          </h2>
          {onAllTopics && (
            <Button variant="ghost" size="xs" onClick={onAllTopics}>
              All topics
            </Button>
          )}
        </div>
      )}
      <LedgerEntries entries={entries} onOpenChat={onOpenChat} loading={loading} />

      {suggestions.length > 0 && (
        <section aria-label="Related topics" className="flex min-w-0 flex-col gap-1">
          <h3 className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground">Related topics</h3>
          {suggestions.map((topic) => (
            <div key={topic.slug} className="flex min-w-0 items-center gap-2 text-sm">
              <span className="min-w-0 flex-1 truncate">{topic.name || topic.slug}</span>
              {onAttach && (
                <Button variant="ghost" size="xs" onClick={() => onAttach(topic.slug)}>
                  Attach
                </Button>
              )}
            </div>
          ))}
        </section>
      )}
    </div>
  );
}

type LedgerAnswer = {
  topics?: { slug: string; name?: string }[];
  entries?: LedgerEntry[];
  suggestions?: TopicSuggestion[];
};

async function ask<T>(body: Record<string, unknown>): Promise<T | null> {
  try {
    const res = await request('/api/workbench/ledger', {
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

/** The ledger of chat `sessionId`, read every five seconds while shown. */
export function LedgerPanel({
  sessionId,
  onOpenChat,
  topic = null,
}: {
  sessionId: string;
  onOpenChat: (chat: string) => void;
  /** Show only this topic's entries, under its name (a topic chip opened the view). */
  topic?: string | null;
}) {
  const [view, setView] = useState<LedgerAnswer | null>(null);
  // Narrowed by the chip until "All topics" is pressed; a new chip press narrows again.
  const [narrowed, setNarrowed] = useState<string | null>(topic);
  useEffect(() => setNarrowed(topic), [topic]);
  // Only a failed first read is shown; a failed refresh keeps what was read.
  const [failed, setFailed] = useState(false);

  const load = useCallback(async () => {
    const answer = await ask<LedgerAnswer>({ action: 'view', session: sessionId });
    if (answer) setView(answer);
    setFailed(!answer);
  }, [sessionId]);

  useEffect(() => {
    setView(null);
    setFailed(false);
    if (!sessionId) return;
    void load();
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [sessionId, load]);

  const attach = useCallback(
    async (topic: string) => {
      await ask({ action: 'attach', session: sessionId, topic });
      await load();
    },
    [sessionId, load],
  );

  const entries = view?.entries ?? [];
  const named = narrowed ? (view?.topics ?? []).find((t) => t.slug === narrowed) : undefined;
  return (
    <LedgerView
      entries={narrowed ? entries.filter((entry) => entry.topic === narrowed) : entries}
      topicName={narrowed ? named?.name || narrowed : null}
      onAllTopics={() => setNarrowed(null)}
      suggestions={view?.suggestions ?? []}
      onOpenChat={onOpenChat}
      onAttach={(slug) => void attach(slug)}
      loading={!view && !failed}
      failed={!view && failed}
      onRetry={() => {
        setFailed(false);
        void load();
      }}
    />
  );
}
