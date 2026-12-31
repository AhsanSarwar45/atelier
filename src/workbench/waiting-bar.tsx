/**
 * What in this chat needs the user, pinned above the composer. Each item is
 * also on its own card, which by the time the user looks has usually scrolled
 * away, so the chat looked finished while its agent sat waiting for an answer.
 *
 * The bar pins what the item's importance pins (`shows.pinned`) and nothing
 * else decides it. What stops an agent comes first. The answers are the card's
 * own (`decisions.tsx`), so an answer here is the answer there, and a pin goes
 * when the list is read again after it.
 *
 * More than two that wait for an answer collapse to a count. One that asks for
 * nothing, such as live root access, stays in view beside it.
 */
'use client';

import { useMemo, useState } from 'react';

import { ChevronDown, ChevronRight, Hand } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { cn } from '@/lib/utils';
import { useNewBlocker } from '@/workbench/chat-motion';
import { ChatSection } from '@/workbench/chat-section';
import { Pin } from '@/workbench/decisions';
import { Folded, PIN_CONTAINER } from '@/workbench/pin-row';
import { openTaskDetail } from '@/workbench/tasks/open-task';
import type { Task } from '@/workbench/tasks/types';
import { counted, type Importance, type Waiting } from '@/workbench/waiting';

/** More than this many fold into "N waiting for you". */
const OPEN_UP_TO = 2;

const ORDER: Record<Importance, number> = { blocking: 0, important: 1, ongoing: 2, low: 3 };

// Keep a departing row in its original slot while the other rows continue
// receiving updates. When the last row goes, close the entire panel instead.
function PinnedRows({ items, tasks, onOpenTask, shown, divider }: {
  items: Waiting[];
  tasks: ReadonlyMap<number, Task>;
  onOpenTask: (number: number) => void;
  shown: (item: Waiting) => boolean;
  divider: string;
}) {
  const [previous, setPrevious] = useState(() => items.map(item => item.key));
  const live = new Map(items.map(item => [item.key, item]));
  const keys = [...live.keys()];
  previous.forEach((key, index) => {
    if (!live.has(key)) keys.splice(index, 0, key);
  });
  if (keys.length !== previous.length || keys.some((key, i) => key !== previous[i])) setPrevious(keys);
  const last = items.at(-1)?.key;
  return keys.map(key => {
    const item = live.get(key);
    return (
      <ChatSection key={key} onClosed={() => setPrevious(rows => rows.filter(row => row !== key))}>
        {item && (
          <Folded
            open={shown(item)}
            data-testid="waiting-line"
            data-kind={item.kind}
            data-key={item.key}
            data-importance={item.importance}
            className={key !== last ? divider : undefined}
          >
            <Pin item={item} task={item.task !== null ? tasks.get(item.task) : undefined} onOpenTask={onOpenTask} />
          </Folded>
        )}
      </ChatSection>
    );
  });
}

export function WaitingBar({ items, tasks, ready = true, onOpenTask = openTaskDetail }: {
  ready?: boolean;
  /** What can need the user in this chat, pinned or not, oldest first. */
  items: Waiting[];
  /** The project's tasks as the chat knows them, for the task buttons. */
  tasks: ReadonlyMap<number, Task>;
  /** Opens a task's detail; the Tasks tab by default. */
  onOpenTask?: (number: number) => void;
}) {
  const [open, setOpen] = useState(false);
  const pinned = items.filter((item) => item.shows.pinned).sort((a, b) => ORDER[a.importance] - ORDER[b.importance]);
  const blockers = useMemo(() => ready
    ? items.filter((item) => item.shows.pinned && item.importance === 'blocking').map((item) => item.key)
    : null, [items, ready]);
  const attention = useNewBlocker(blockers);
  const waits = counted(pinned).length;
  const divider = cn('border-b', waits > 0 ? 'border-amber-500/30' : 'border-border/60');
  const folds = waits > OPEN_UP_TO;
  const shown = (item: Waiting) => !folds || open || !item.shows.counted;
  return (
    <ChatSection>
      {pinned.length > 0 && (
        <div data-testid="waiting-bar" data-count={pinned.length} className="mx-auto mb-2 w-full max-w-[110ch] px-4">
          <Panel
            ref={attention}
            tone={waits > 0 ? 'attention' : 'default'}
            inset="none"
            className={cn(PIN_CONTAINER, 'max-h-[50dvh] overflow-y-auto')}
          >
            {folds && (
              <Button
                type="button"
                variant="ghost"
                size="md"
                data-testid="waiting-bar-toggle"
                aria-expanded={open}
                onClick={() => setOpen((was) => !was)}
                className={cn('flex w-full justify-start gap-2 rounded-none px-3 text-left font-medium hover:bg-amber-500/10', divider)}
              >
                <Hand className="size-3.5 shrink-0 text-warning" aria-hidden="true" />
                <span className="flex-1">{`${waits} waiting for you`}</span>
                {open ? <ChevronDown className="size-4 shrink-0" aria-hidden="true" /> : <ChevronRight className="size-4 shrink-0" aria-hidden="true" />}
              </Button>
            )}
            <PinnedRows items={pinned} tasks={tasks} onOpenTask={onOpenTask} shown={shown} divider={divider} />
          </Panel>
        </div>
      )}
    </ChatSection>
  );
}
