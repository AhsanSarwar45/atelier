/** A value from 0 to 100 as a coloured ring: a score, a reputation, and how far a download is. */
import type { ComponentPropsWithoutRef } from 'react';

import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';

/** Good, middling and poor, in the theme's own colours. */
export const level = (score: number): string => (score >= 70 ? 'text-success' : score >= 40 ? 'text-warning' : 'text-danger');

const SIZE = { lg: 'size-14 text-lg', md: 'size-11 text-sm', sm: 'size-9 text-xs', xs: 'size-5' };
const RADIUS = 20;
/** A whole ring is a little longer than itself, so that no gap shows where it closes. */
const arc = (from: number, length: number) => ({ strokeDasharray: `${length >= 100 ? 101 : length} 101`, strokeDashoffset: -from });

interface RingProps extends ComponentPropsWithoutRef<'div'> {
  /** Null draws a dashed ring: there is no value yet. */
  value: number | null;
  /** What the value lost, as a faint arc after it. */
  lost?: number;
  size?: keyof typeof SIZE;
  /** The colour of the ring; without one, that of a good, middling or poor value. */
  tone?: string;
}

/** The ring, always of the same length, so that two values can be compared at a glance. Its content is in the middle. */
export function Ring({ value, lost = 0, size = 'md', tone, className, children, ...rest }: RingProps) {
  return (
    <div className={cn('relative grid shrink-0 place-items-center font-semibold tabular-nums', SIZE[size], className)} {...rest}>
      <svg viewBox="0 0 44 44" className="absolute inset-0 size-full -rotate-90" fill="none" strokeWidth={size === 'xs' ? 6 : 3.5} aria-hidden="true">
        <circle cx={22} cy={22} r={RADIUS - (size === 'xs' ? 1 : 0)} pathLength={100} className="stroke-t-muted/25" strokeDasharray={value === null ? '3 2' : undefined} />
        {value !== null && (
          <g className={cn('stroke-current', tone ?? level(value))}>
            {lost > 0 && <circle cx={22} cy={22} r={RADIUS} pathLength={100} className="opacity-35 transition-all duration-500" style={arc(value, Math.min(100 - value, lost))} />}
            <circle cx={22} cy={22} r={RADIUS - (size === 'xs' ? 1 : 0)} pathLength={100} className="transition-all duration-500 motion-reduce:transition-none" style={arc(0, value)} />
          </g>
        )}
      </svg>
      {children}
    </div>
  );
}

/** How far some work is. While nothing says how much is left, the ring turns. */
export function ProgressRing({ value, size = 'md', label }: { value: number | undefined; size?: 'md' | 'xs'; label: string }) {
  const done = value === undefined ? undefined : Math.round(Math.min(100, Math.max(0, value)));
  const said = { role: 'progressbar', 'aria-label': label, 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': done };
  if (done === undefined) {
    return (
      <span {...said} className={cn('grid shrink-0 place-items-center text-info', SIZE[size])}>
        <Spinner size="inherit" className={size === 'md' ? 'size-6' : 'size-4'} />
      </span>
    );
  }
  return (
    <Ring value={done} size={size} tone="text-info" {...said}>
      {size === 'md' && <span className="text-xs text-t-primary">{done}%</span>}
    </Ring>
  );
}
