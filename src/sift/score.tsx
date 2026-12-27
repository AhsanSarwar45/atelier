/** A video's score and what moved it. */
import { Bot, Clock, Minus, Music, SlidersHorizontal, Target, ThumbsDown, ThumbsUp, TriangleAlert, Volume2, type LucideIcon } from 'lucide-react';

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

const WAITS: Record<Card['status'], { text: string; icon: LucideIcon }> = {
  scored: { text: 'Not scored', icon: Minus },
  queued: { text: 'Queued', icon: Clock },
  failed: { text: 'Couldn’t score', icon: TriangleAlert },
  notQueued: { text: 'Not queued', icon: Minus },
};

/** Good, middling and poor, in the theme's own colours. */
const level = (score: number): string => (score >= 70 ? 'text-success' : score >= 40 ? 'text-warning' : 'text-danger');

const SIZE = { md: 'size-11 text-sm', sm: 'size-9 text-xs' };
const RADIUS = 20;
/** A whole ring is a little longer than itself, so that no gap shows where it closes. */
const arc = (from: number, length: number) => ({ strokeDasharray: `${length >= 100 ? 101 : length} 101`, strokeDashoffset: -from });

/**
 * The score of a video in a list: always a ring of the same size, so that two
 * scores can be compared at a glance. The faint arc after it is what the score
 * lost. A video without a score has the same ring, with its state inside.
 */
export function ScoreRing({ card, size = 'md', className }: { card: Card; size?: keyof typeof SIZE; className?: string }) {
  const score = card.score === null ? null : Math.round(card.score);
  const lost = changesOf(card).reduce((sum, change) => sum + Math.max(0, -change.points), 0);
  const Waits = WAITS[card.status].icon;
  return (
    <div
      {...(score === null ? { 'aria-hidden': true } : { role: 'img', 'aria-label': `Score ${score} of 100` })}
      className={cn('relative grid shrink-0 place-items-center font-semibold tabular-nums', SIZE[size], className)}
    >
      <svg viewBox="0 0 44 44" className="absolute inset-0 size-full -rotate-90" fill="none" strokeWidth={3.5} aria-hidden="true">
        <circle cx={22} cy={22} r={RADIUS} pathLength={100} className="stroke-t-muted/25" strokeDasharray={score === null ? '3 2' : undefined} />
        {score !== null && (
          <g className={cn('stroke-current', level(score))}>
            <circle cx={22} cy={22} r={RADIUS} pathLength={100} className="opacity-35 transition-all duration-500" style={arc(score, Math.min(100 - score, lost))} />
            <circle cx={22} cy={22} r={RADIUS} pathLength={100} className="transition-all duration-500" style={arc(0, score)} />
          </g>
        )}
      </svg>
      {score === null ? (
        card.scoring ? <Spinner size="sm" className="text-t-secondary" /> : <Waits className="size-4 text-t-muted" />
      ) : (
        <span data-testid="score" className="text-t-primary">
          {score}
        </span>
      )}
    </div>
  );
}

/** What moved the score, or why there is none. */
export function ScoreChanges({ card, className }: { card: Card; className?: string }) {
  const changes = card.score === null ? [] : changesOf(card);
  return (
    <div className={cn('flex min-w-0 flex-wrap items-center gap-x-2.5 gap-y-1 text-xs text-t-tertiary', className)}>
      {card.scoring ? <span>Scoring…</span> : card.score === null && <span>{WAITS[card.status].text}</span>}
      {changes.map(({ key, icon: Icon, points, why }) => (
        <Tooltip key={key} label={`${signed(points)}: ${why}`}>
          <span role="img" aria-label={`${signed(points)}: ${why}`} className={cn('relative z-10 inline-flex items-center gap-1 tabular-nums', points > 0 ? 'text-success' : 'text-danger')}>
            <Icon className="size-3.5" aria-hidden="true" />
            {signed(points)}
          </span>
        </Tooltip>
      ))}
    </div>
  );
}
