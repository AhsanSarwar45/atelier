'use client';

/**
 * Topic chips in the chat header (docs/designs/watchers-and-topics.md §9):
 * one chip per ledger topic the chat is filed under; a click opens that
 * topic's ledger.
 */

import { useCallback, useEffect, useState } from 'react';

import { BookOpen } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';

export type ChipTopic = { slug: string; name: string };

export function TopicChips({ topics, onOpen }: { topics: ChipTopic[]; onOpen: (slug: string) => void }) {
  if (topics.length === 0) return null;
  return (
    <>
      {topics.map((topic) => (
        <Tooltip key={topic.slug} label={`Ledger: ${topic.name}`}>
          <Badge variant="secondary" appearance="light" size="sm" shape="circle" className="max-w-48 shrink gap-1">
            <Button
              variant="ghost"
              size="none"
              data-testid="chat-topic-chip"
              data-topic={topic.slug}
              aria-label={`Open the ${topic.name} ledger`}
              onClick={() => onOpen(topic.slug)}
              className="min-w-0 gap-1"
            >
              <BookOpen className="size-3 shrink-0" aria-hidden="true" />
              <span data-truncate className="min-w-0 truncate">
                {topic.name}
              </span>
            </Button>
          </Badge>
        </Tooltip>
      ))}
    </>
  );
}

/** The topics chat `sessionId` is filed under, read every ten seconds. */
export function useChatTopics(sessionId: string | null): ChipTopic[] {
  const [topics, setTopics] = useState<ChipTopic[]>([]);
  const load = useCallback(async () => {
    if (!sessionId) return;
    try {
      const res = await request('/api/workbench/ledger', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ action: 'topics', session: sessionId }),
      });
      if (!res.ok) return;
      const answer = (await res.json()) as { topics?: { slug: string; name?: string }[] };
      setTopics((answer.topics ?? []).map((t) => ({ slug: t.slug, name: t.name || t.slug })));
    } catch {
      // A failed read keeps what was read.
    }
  }, [sessionId]);
  useEffect(() => {
    setTopics([]);
    if (!sessionId) return;
    void load();
    const timer = setInterval(() => void load(), 10_000);
    return () => clearInterval(timer);
  }, [sessionId, load]);
  return topics;
}
