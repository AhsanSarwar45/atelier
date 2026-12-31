/** A video's score and what moved it. */
import { Minus, TriangleAlert, type LucideIcon } from 'lucide-react';

import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { criterionIcon, ICON } from '@/sift/icons';
import { Ring } from '@/sift/ring';
import { AI_USE, named, signed } from '@/sift/words';

interface Change {
  key: string;
  points: number;
  why: string;
}

/** What moved the score away from the quality of the content. */
export function changesOf(card: Card): Change[] {
  const points = card.points ?? {};
  const sure = card.aiConfidence === null ? '' : `, ${Math.round(card.aiConfidence)}% confidence`;
  const all: Change[] = [
    { key: 'ai', points: points.ai ?? 0, why: `${named(AI_USE, card.aiUse) || 'AI-written script'}${sure}` },
    { key: 'music', points: points.music ?? 0, why: 'Background music' },
    { key: 'effects', points: points.effects ?? 0, why: 'Sound effects' },
    { key: 'relevance', points: points.relevance ?? 0, why: 'Less relevant to the topic' },
    { key: 'creator', points: points.creator ?? 0, why: 'Your ratings of this creator' },
    ...(card.own ?? []).map((own) => ({ key: own.id, points: own.points, why: own.note ? `${own.text}: ${own.note}` : own.text })),
  ];
  return all.filter((one) => Math.round(one.points) !== 0);
}

const WAITS: Record<Card['status'], { text: string; icon: LucideIcon }> = {
  scored: { text: 'Not scored', icon: Minus },
  queued: { text: 'Queued', icon: ICON.queued },
  failed: { text: 'Couldn’t score', icon: TriangleAlert },
  notQueued: { text: 'Not queued', icon: Minus },
};

/**
 * The score of a video: in a list always a ring of the same size, so that two
 * scores can be compared at a glance. The faint arc after it is what the score
 * lost. A video without a score has the same ring, with its state inside.
 */
export function ScoreRing({ card, size, className }: { card: Card; size?: 'lg' | 'md' | 'sm'; className?: string }) {
  const score = card.score === null ? null : Math.round(card.score);
  const lost = changesOf(card).reduce((sum, change) => sum + Math.max(0, -change.points), 0);
  const Waits = WAITS[card.status].icon;
  return (
    <Ring value={score} lost={lost} size={size} className={className} {...(score === null ? { 'aria-hidden': true } : { role: 'img', 'aria-label': `Score ${score} of 100` })}>
      {score === null ? (
        card.scoring ? <Spinner size="sm" className="text-t-secondary" /> : <Waits className="size-4 text-t-muted" />
      ) : (
        <span data-testid="score" className="text-t-primary">
          {score}
        </span>
      )}
    </Ring>
  );
}

/** What moved the score, or why there is none. */
export function ScoreChanges({ card, className }: { card: Card; className?: string }) {
  const changes = card.score === null ? [] : changesOf(card);
  return (
    <div className={cn('flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1 text-xs text-t-tertiary', className)}>
      {card.scoring ? <span>Scoring…</span> : card.score === null && <span>{WAITS[card.status].text}</span>}
      {changes.map(({ key, points, why }) => {
        const Icon = criterionIcon(key, points);
        return (
          <Tooltip key={key} label={`${signed(points)}: ${why}`}>
            <span role="img" aria-label={`${signed(points)}: ${why}`} className={cn('relative z-10 inline-flex items-center gap-1 tabular-nums', points > 0 ? 'text-success' : 'text-danger')}>
              <Icon className="size-3.5" aria-hidden="true" />
              {signed(points)}
            </span>
          </Tooltip>
        );
      })}
    </div>
  );
}
