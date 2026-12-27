/** A video's score and what moved it. */
import { Bot, Music, SlidersHorizontal, Target, ThumbsDown, ThumbsUp, Volume2, type LucideIcon } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { AI_USE, named, signed } from '@/sift/words';

interface Change {
  key: string;
  icon: LucideIcon;
  points: number;
  why: string;
}

/** What moved the score away from the quality of the content. */
export function changesOf(card: Card): Change[] {
  const points = card.points ?? {};
  const sure = card.aiConfidence === null ? '' : `, ${Math.round(card.aiConfidence)}% confidence`;
  const all: Change[] = [
    { key: 'ai', icon: Bot, points: points.ai ?? 0, why: `${named(AI_USE, card.aiUse) || 'AI-written script'}${sure}` },
    { key: 'music', icon: Music, points: points.music ?? 0, why: 'Background music' },
    { key: 'effects', icon: Volume2, points: points.effects ?? 0, why: 'Sound effects' },
    { key: 'relevance', icon: Target, points: points.relevance ?? 0, why: 'Less relevant to the topic' },
    { key: 'creator', icon: (points.creator ?? 0) > 0 ? ThumbsUp : ThumbsDown, points: points.creator ?? 0, why: 'Your ratings of this creator' },
    ...(card.own ?? []).map((own) => ({ key: own.id, icon: SlidersHorizontal, points: own.points, why: own.note ? `${own.text}: ${own.note}` : own.text })),
  ];
  return all.filter((one) => Math.round(one.points) !== 0);
}

/** The score as a bar, with the points it lost shown behind it. */
export function ScoreBar({ score, lost = 0, label, className }: { score: number; lost?: number; label: string; className?: string }) {
  return (
    <div role="img" aria-label={label} className={cn('flex h-1.5 overflow-hidden rounded-full bg-surface-overlay', className)}>
      <span className="bg-primary" style={{ width: `${score}%` }} />
      <span className="bg-danger/50" style={{ width: `${Math.min(100 - score, lost)}%` }} />
    </div>
  );
}

const WAITS: Record<Card['status'], string> = { scored: 'Not scored', queued: 'Queued', failed: 'Couldn’t score', notQueued: 'Not queued' };

/**
 * The score of a card. Every bar of a list has the same length, so that they
 * can be compared: what moved the score stands above it, never beside it.
 */
export function ScoreLine({ card, className }: { card: Card; className?: string }) {
  if (card.score === null) {
    return (
      <div className={cn('flex min-h-5 items-center gap-2 text-xs text-t-tertiary', className)}>
        {card.scoring && <Spinner size="xs" />}
        {card.scoring ? 'Scoring…' : WAITS[card.status]}
      </div>
    );
  }
  const changes = changesOf(card);
  const lost = changes.reduce((sum, change) => sum + Math.max(0, -change.points), 0);
  const score = Math.round(card.score);
  return (
    <div className={cn('flex flex-col gap-1', className)}>
      <div className="flex min-h-5 flex-wrap items-center gap-1.5">
        <span data-testid="score" className="mr-auto text-sm font-semibold tabular-nums text-t-primary">
          {score}
        </span>
        {card.scoring && <Spinner size="xs" className="shrink-0 text-t-muted" />}
        {changes.map(({ key, icon: Icon, points, why }) => (
          <Tooltip key={key} label={`${signed(points)}: ${why}`}>
            <Badge size="xs" variant={points > 0 ? 'success' : 'destructive'} appearance="light" role="img" aria-label={`${signed(points)}: ${why}`}>
              <Icon aria-hidden="true" />
              <span className="tabular-nums">{signed(points)}</span>
            </Badge>
          </Tooltip>
        ))}
      </div>
      <ScoreBar score={score} lost={lost} label={`Score ${score} of 100`} className="w-full" />
    </div>
  );
}
