/** The filters over a list. */
'use client';

import { useEffect, useRef, type ReactNode } from 'react';

import { SlidersHorizontal } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { SideScroll } from '@/components/ui/side-scroll';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { usePhoneScreen } from '@/lib/screen-width';
import { cn } from '@/lib/utils';
import { Pick, type Choice } from '@/sift/fields';
import { useTopics } from '@/sift/live';

const SELECT = 'h-8 w-auto shrink-0 gap-2 border-transparent bg-surface-raised shadow-none hover:bg-surface-overlay sm:w-auto';

/** The line over a list, which stays while the list scrolls. */
export const FilterBar = ({ children, className }: { children: ReactNode; className?: string }) => (
  <div role="toolbar" aria-label="Filters" className={cn('flex min-h-12 shrink-0 items-center gap-2 px-4 pt-2 sm:px-6', className)}>
    {children}
  </div>
);

/** Selects that a phone puts behind one button. */
export function Folded({ active, children }: {
  /** One of them is set. */
  active: boolean;
  children: ReactNode;
}) {
  const phone = usePhoneScreen();
  if (!phone) return <div className="flex shrink-0 items-center gap-2">{children}</div>;
  return (
    <Popover>
      <PopoverTrigger asChild>
        <Button variant="secondary" size="icon" aria-label={active ? 'Filters, some are set' : 'Filters'} data-reach="band" className="relative order-first rounded-full">
          <SlidersHorizontal aria-hidden="true" />
          {active && <span className="absolute right-0 top-0 size-2.5 rounded-full bg-info ring-2 ring-surface-base" />}
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" className="flex w-64 flex-col gap-2 p-3 [&>button]:h-11 [&>button]:w-full">
        {children}
      </PopoverContent>
    </Popover>
  );
}

const ALL = 'all';

/** The topics as a line of names, one of which narrows the list. */
export function TopicChips({ value, onChange }: { value: string; onChange: (topic: string) => void }) {
  const { data: topics } = useTopics();
  const row = useRef<HTMLDivElement>(null);
  const ready = Boolean(topics?.length);
  useEffect(() => {
    // The chosen one may be outside the visible part of a long line.
    if (ready) row.current?.querySelector('[data-state=on]')?.scrollIntoView({ block: 'nearest', inline: 'center' });
  }, [ready, value]);
  if (!topics || topics.length === 0) return <div className="flex-1" />;
  return (
    <SideScroll className="flex-1" contentClassName="py-1">
      <ToggleGroup ref={row} type="single" variant="chip" size="sm" aria-label="Topic" className="gap-1.5 px-0.5" value={value || ALL} onValueChange={(next) => onChange(next === ALL ? '' : next)}>
        <ToggleGroupItem value={ALL}>All topics</ToggleGroupItem>
        {topics.map((topic) => (
          <ToggleGroupItem key={topic.id} value={String(topic.id)} title={topic.name}>
            <span className="max-w-44 truncate">{topic.name}</span>
          </ToggleGroupItem>
        ))}
      </ToggleGroup>
    </SideScroll>
  );
}

const AGES: Choice[] = [
  { value: '7', label: 'Past week' },
  { value: '31', label: 'Past month' },
  { value: '183', label: 'Past 6 months' },
  { value: '366', label: 'Past year' },
];

export const AgePick = ({ value, onChange }: { value: string; onChange: (days: string) => void }) => (
  <Pick label="Published" none="Any date" value={value || null} choices={AGES} onChange={(next) => onChange(next ?? '')} className={SELECT} />
);

const STATUSES: Choice[] = [
  { value: 'scored', label: 'Scored' },
  { value: 'queued', label: 'Queued' },
  { value: 'failed', label: 'Failed' },
  { value: 'notQueued', label: 'Not queued' },
];

export const StatusPick = ({ value, onChange }: { value: string; onChange: (status: string) => void }) => (
  <Pick label="Status" none="Any status" value={value || null} choices={STATUSES} onChange={(next) => onChange(next ?? '')} className={SELECT} />
);

export const SortPick = ({ value, choices, onChange }: { value: string; choices: Choice[]; onChange: (sort: string) => void }) => (
  <Pick label="Sort" caption="Sort" value={value || choices[0].value} choices={choices} onChange={(next) => onChange(next === choices[0].value ? '' : (next ?? ''))} className={SELECT} />
);
