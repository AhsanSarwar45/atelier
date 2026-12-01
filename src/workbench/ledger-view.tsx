'use client';

/**
 * The Ledger view of a chat's details (docs/designs/ledgers-and-watchers.md,
 * How it looks): the charter of the chat's topics, then their entries,
 * filtered by type, each linking to the chat it came from.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import { Button } from '@/components/ui/button';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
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

export type Charter = {
  goal: string;
  done_when?: string[];
  constraints?: { text: string; source?: string }[];
  non_goals?: string[];
};

export type CharterProposal = { id: number | string; status?: string; charter: Charter };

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

const capital = (word: string) => (word ? word[0]!.toUpperCase() + word.slice(1).replace(/-/g, ' ') : word);

function chatHref(chat: string): string {
  const search = typeof window === 'undefined' ? '' : window.location.search;
  return addressWith(new URLSearchParams(search), { tab: 'chat', chat, message: null });
}

function CharterLines({ label, lines }: { label: string; lines: string[] }) {
  if (lines.length === 0) return null;
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="text-xs font-medium text-muted-foreground">{label}</span>
      {lines.map((line, n) => (
        <p key={n} className="break-words text-sm">
          {line}
        </p>
      ))}
    </div>
  );
}

function CharterBody({ charter }: { charter: Charter }) {
  return (
    <>
      <CharterLines label="Goal" lines={[charter.goal]} />
      <CharterLines label="Done when" lines={charter.done_when ?? []} />
      <CharterLines label="Constraints" lines={(charter.constraints ?? []).map((c) => c.text)} />
      <CharterLines label="Non-goals" lines={charter.non_goals ?? []} />
    </>
  );
}

export function LedgerView({
  charter,
  entries,
  onOpenChat,
  proposals = [],
  onApprove,
  onDecline,
  suggestions = [],
  onAttach,
}: {
  charter: Charter | null;
  entries: LedgerEntry[];
  onOpenChat: (chat: string) => void;
  proposals?: CharterProposal[];
  onApprove?: (proposal: CharterProposal['id']) => void;
  onDecline?: (proposal: CharterProposal['id']) => void;
  suggestions?: TopicSuggestion[];
  onAttach?: (slug: string) => void;
}) {
  const [type, setType] = useState<string>('all');
  const shown = useMemo(() => (type === 'all' ? entries : entries.filter((e) => e.type === type)), [entries, type]);
  const waiting = proposals.filter((p) => !p.status || p.status === 'waiting');

  return (
    <div className="flex min-w-0 flex-col gap-3">
      <section aria-label="Charter" className="flex min-w-0 flex-col gap-2 rounded-md border border-border/60 p-2">
        <h3 className="text-xs font-semibold">Charter</h3>
        {charter ? <CharterBody charter={charter} /> : <p className="text-sm text-muted-foreground">No charter</p>}
        {waiting.map((proposal) => (
          <div key={proposal.id} className="flex min-w-0 flex-col gap-2 border-t border-border/60 pt-2">
            <span className="text-xs font-medium">Proposed change</span>
            <CharterBody charter={proposal.charter} />
            <div className="flex gap-2">
              {onApprove && (
                <Button variant="outline" size="xs" onClick={() => onApprove(proposal.id)}>
                  Approve
                </Button>
              )}
              {onDecline && (
                <Button variant="ghost" size="xs" onClick={() => onDecline(proposal.id)}>
                  Decline
                </Button>
              )}
            </div>
          </div>
        ))}
      </section>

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

      {shown.length === 0 ? (
        <p className="text-sm text-muted-foreground">No entries</p>
      ) : (
        <ul aria-label="Entries" className="flex min-w-0 flex-col gap-1">
          {shown.map((entry) => (
            <li
              key={`${entry.topic ?? ''}-${entry.id}`}
              aria-label={entry.title}
              className="flex min-w-0 flex-col gap-0.5 rounded-md px-1.5 py-1 hover:bg-muted/50"
            >
              <div className="flex min-w-0 items-center gap-2 text-sm">
                <span className="shrink-0 text-xs text-muted-foreground">#{entry.id}</span>
                <span data-truncate className="min-w-0 flex-1 truncate" title={entry.title}>
                  {entry.title}
                </span>
              </div>
              <div className="flex min-w-0 flex-wrap items-center gap-x-2 text-xs text-muted-foreground">
                <span>{capital(entry.status)}</span>
                {entry.review && <span className="text-warning">Needs review</span>}
                {entry.chat && (
                  <a
                    href={chatHref(entry.chat)}
                    className="min-w-0 truncate underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                    onClick={(event) => {
                      event.preventDefault();
                      onOpenChat(entry.chat!);
                    }}
                  >
                    {entry.chatTitle || 'Chat'}
                  </a>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}

      {suggestions.length > 0 && (
        <section aria-label="Related topics" className="flex min-w-0 flex-col gap-1">
          <h3 className="text-xs font-semibold">Related topics</h3>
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
  topics?: unknown[];
  charter: Charter | null;
  proposals?: CharterProposal[];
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
export function LedgerPanel({ sessionId, onOpenChat }: { sessionId: string; onOpenChat: (chat: string) => void }) {
  const [view, setView] = useState<LedgerAnswer | null>(null);

  const load = useCallback(async () => {
    const answer = await ask<LedgerAnswer>({ action: 'view', session: sessionId });
    if (answer) setView(answer);
  }, [sessionId]);

  useEffect(() => {
    setView(null);
    if (!sessionId) return;
    void load();
    const timer = setInterval(() => void load(), 5000);
    return () => clearInterval(timer);
  }, [sessionId, load]);

  const approve = useCallback(
    async (proposal: CharterProposal['id']) => {
      await ask({ action: 'charter.approve', actor: 'owner', session: sessionId, proposal });
      await load();
    },
    [sessionId, load],
  );

  const decline = useCallback(
    async (proposal: CharterProposal['id']) => {
      await ask({ action: 'charter.decline', actor: 'owner', session: sessionId, proposal });
      await load();
    },
    [sessionId, load],
  );

  const attach = useCallback(
    async (topic: string) => {
      await ask({ action: 'attach', session: sessionId, topic });
      await load();
    },
    [sessionId, load],
  );

  return (
    <LedgerView
      charter={view?.charter ?? null}
      entries={view?.entries ?? []}
      proposals={view?.proposals ?? []}
      suggestions={view?.suggestions ?? []}
      onOpenChat={onOpenChat}
      onApprove={(id) => void approve(id)}
      onDecline={(id) => void decline(id)}
      onAttach={(slug) => void attach(slug)}
    />
  );
}
