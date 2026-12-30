'use client';

/**
 * The one card and the one list for everything a chat has working beside it:
 * the subagents it started, the worker chats it started and the watchers it
 * runs (docs/designs/ledgers-and-watchers.md, How it looks).
 *
 * The card is the subagent card made general: a kind mark and word, the name,
 * a line of stats each wearing its own icon, the shared state chip saying what
 * it is doing now, and a strip of icon buttons under a rule. The list draws the
 * live ones first and keeps the finished ones behind one toggle that says how
 * many there are, and past twelve rows mounts only the cards on screen.
 */

import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { useVirtualizer } from '@tanstack/react-virtual';
import { ChevronDown, ChevronRight, type LucideIcon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Row } from '@/components/ui/row';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { ChatState } from '@/workbench/chat-state';
import { ChatStateChip } from '@/workbench/chat-state-chip';

type Icon = LucideIcon;

export interface AgentCardProps {
  /** Which list it belongs to, for tests and styling hooks. */
  kind: string;
  /** The kind in one word, drawn small and upper-case beside the mark. */
  kindLabel: string;
  /** The kind's mark: a lucide icon, or a provider's own. */
  icon: ReactNode;
  kindTestId?: string;
  /** Something said about the kind beside its word, such as an agent type. */
  badge?: ReactNode;
  /** What it is: a chat's name, a subagent's task, a watcher's name. */
  name: string;
  /** The whole name, in a tooltip, when the card cuts it short. */
  nameTip?: string;
  nameTestId?: string;
  /** What the whole card does when pressed, said to a screen reader and in a tooltip. */
  openLabel?: string;
  onOpen?: () => void;
  openTestId?: string;
  /** The stats line: {@link CardStat}s. */
  stats?: ReactNode;
  state: ChatState;
  stateTestId?: string;
  /** Under the chip, inside the pressable part: a finished subagent's answer. */
  after?: ReactNode;
  /** The strip under the card: {@link CardActions}. */
  actions?: ReactNode;
  /** Finished: drawn quieter, the eye belongs on what is still moving. */
  quiet?: boolean;
  /** The list item's own name, when it is not the card's name. */
  label?: string;
}

export function AgentCard({
  kind,
  kindLabel,
  kindTestId,
  icon,
  badge,
  name,
  nameTip,
  nameTestId,
  openLabel,
  onOpen,
  openTestId,
  stats,
  state,
  stateTestId,
  after,
  actions,
  quiet = false,
  label,
}: AgentCardProps) {
  const body = (
    <>
      <div className="flex min-w-0 items-center gap-1.5">
        <span data-slot="agent-card-icon" className="flex shrink-0 items-center text-muted-foreground">
          {icon}
        </span>
        <span
          data-testid={kindTestId}
          data-slot="agent-card-kind"
          className="shrink-0 text-[10px] font-medium uppercase tracking-wide text-muted-foreground"
        >
          {kindLabel}
        </span>
        {badge}
      </div>
      <Tooltip label={nameTip ?? name}>
        <span data-testid={nameTestId} data-slot="agent-card-name" className="block min-w-0 truncate">
          {name}
        </span>
      </Tooltip>
      {stats && (
        // Wraps on a narrow rail rather than cutting the last stats off.
        <div data-slot="agent-card-stats" className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-0.5 font-mono text-[11px] text-muted-foreground">
          {stats}
        </div>
      )}
      <span data-slot="agent-card-state" className="block min-w-0">
        <ChatStateChip state={state} size="inline" testId={stateTestId} className="text-[11px]" />
      </span>
      {after}
    </>
  );
  return (
    <Panel
      role="listitem"
      inset="none"
      aria-label={label ?? name}
      data-testid="agent-card"
      data-card-kind={kind}
      className={cn('min-w-0 text-xs', quiet && 'opacity-60')}
    >
      {onOpen ? (
        // The whole card is the way in: a click anywhere on it opens it.
        <Tooltip label={openLabel}>
          <Row
            inset="sm"
            aria-label={openLabel}
            data-testid={openTestId}
            onClick={onOpen}
            // `overflow-hidden` because the row is a button, and some phone
            // browsers lay a button's contents out at their full text width
            // whatever the button's own width is. There the name and the status
            // line ran past the card's border; clipped here, they stop at it.
            className="flex min-w-0 flex-col gap-1 overflow-hidden"
          >
            {body}
          </Row>
        </Tooltip>
      ) : (
        // Nothing to open, such as a watcher, which has no chat: no button.
        <div className="flex min-w-0 flex-col gap-1 overflow-hidden px-2 py-1.5">{body}</div>
      )}
      {actions}
    </Panel>
  );
}

/** One figure on a card's stats line, with its own mark. */
export function CardStat({
  icon: Mark,
  tip,
  slot,
  testId,
  shrink = false,
  children,
}: {
  icon?: Icon;
  tip?: string;
  slot?: string;
  testId?: string;
  /** Long words, such as a model's name, give way first on a narrow rail. */
  shrink?: boolean;
  children: ReactNode;
}) {
  const stat = (
    <span
      data-slot={slot}
      data-testid={testId}
      className={cn('flex items-center gap-1', shrink ? 'min-w-0 max-w-40 shrink truncate' : 'shrink-0')}
    >
      {Mark && <Mark className="h-3 w-3 shrink-0" aria-hidden="true" />}
      <span className={shrink ? 'truncate' : undefined}>{children}</span>
    </span>
  );
  return tip ? <Tooltip label={tip}>{stat}</Tooltip> : stat;
}

/** The strip of buttons under a card, ruled off from it. */
export function CardActions({
  testId,
  error,
  errorTestId,
  children,
}: {
  testId?: string;
  /** Why the last press did not land: a button coming back to life alone looks like success. */
  error?: string | null;
  errorTestId?: string;
  children: ReactNode;
}) {
  return (
    <div className="border-t border-border/60">
      <div data-testid={testId} className="flex items-center gap-1 px-2 py-1">
        {children}
      </div>
      {error && (
        <p data-testid={errorTestId} className="px-2 pb-1 text-[11px] text-red-500">
          {error}
        </p>
      )}
    </div>
  );
}

/** A button on a card's strip: its icon alone, its name in the tooltip and to a screen reader. */
export function CardAction({
  label,
  icon: Mark,
  onClick,
  disabled,
  testId,
}: {
  label: string;
  icon: Icon;
  onClick: () => void;
  disabled?: boolean;
  testId?: string;
}) {
  return (
    <Tooltip label={label}>
      <Button size="icon" variant="ghost" className="size-6 text-muted-foreground" aria-label={label} data-testid={testId} disabled={disabled} onClick={onClick}>
        <Mark className="h-3.5 w-3.5" aria-hidden="true" />
      </Button>
    </Tooltip>
  );
}

/** How many rows a list draws whole before it mounts only those on screen. */
const WHOLE = 12;

/** What a long list of cards scrolls in: the rail, or a workflow's pane. */
const SCROLLS = '[data-testid="chat-right-rail-body"], [data-testid="agent-view-workflow"]';

/** Shares its container's scrollbar; only visible cards need to mount. */
export function CardList<T>({ rows, keyOf, draw }: { rows: T[]; keyOf: (row: T) => string; draw: (row: T) => ReactNode }) {
  // Small lists also work outside the rail (for example in an agent detail pane).
  return rows.length <= WHOLE ? <>{rows.map(draw)}</> : <VirtualCardList rows={rows} keyOf={keyOf} draw={draw} />;
}

function VirtualCardList<T>({ rows, keyOf, draw }: { rows: T[]; keyOf: (row: T) => string; draw: (row: T) => ReactNode }) {
  const list = useRef<HTMLDivElement>(null);
  const [margin, setMargin] = useState(0);
  const host = () => list.current?.closest<HTMLElement>(SCROLLS) ?? null;
  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: host,
    estimateSize: () => 130,
    getItemKey: (index) => keyOf(rows[index]!),
    overscan: 3,
    scrollMargin: margin,
  });
  useLayoutEffect(() => {
    const scroll = host();
    const element = list.current;
    if (!scroll || !element) return;
    const measure = () =>
      setMargin(element.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop - scroll.clientTop);
    measure();
    // Content above this list can change height independently of its rows.
    const observer = new ResizeObserver(measure);
    for (let node: HTMLElement | null = element.parentElement; node; node = node.parentElement) {
      observer.observe(node);
      if (node === scroll) break;
    }
    return () => observer.disconnect();
  }, []);
  return (
    <div
      ref={list}
      data-testid="virtual-agent-list"
      data-count={rows.length}
      className="relative w-full"
      style={{ height: virtual.getTotalSize() }}
    >
      {virtual.getVirtualItems().map((item) => (
        <div
          key={item.key}
          data-index={item.index}
          ref={virtual.measureElement}
          className="absolute left-0 top-0 w-full pb-1.5"
          style={{ transform: `translateY(${item.start - margin}px)` }}
        >
          {draw(rows[item.index]!)}
        </div>
      ))}
    </div>
  );
}

/** "Show 3 completed", "Hide 1 paused". */
export function groupLabel(showing: boolean, count: number, word: string): string {
  return `${showing ? 'Hide' : 'Show'} ${count} ${word}`;
}

export interface GroupedCardListProps<T> {
  /** Still going, drawn first and always. */
  live: T[];
  /** Over or set aside, behind the toggle. */
  finished: T[];
  /** How many are behind the toggle, when more than `finished` holds (paged history). */
  finishedCount?: number;
  /** What the ones behind the toggle are called: completed, paused. */
  finishedWord?: string;
  finishedMarker?: ReactNode;
  keyOf: (row: T) => string;
  draw: (row: T) => ReactNode;
  /** Controlled toggle, for a list that loads its history when opened. */
  showing?: boolean;
  onToggle?: () => void;
  /** Drawn after the finished rows while they are shown: loading, retry. */
  finishedFooter?: ReactNode;
  testId?: string;
  liveTestId?: string;
  finishedTestId?: string;
}

export function GroupedCardList<T>({
  live,
  finished,
  finishedCount = finished.length,
  finishedWord = 'completed',
  finishedMarker,
  keyOf,
  draw,
  showing: shown,
  onToggle,
  finishedFooter,
  testId,
  liveTestId,
  finishedTestId,
}: GroupedCardListProps<T>) {
  const [own, setOwn] = useState(false);
  const showing = shown ?? own;
  const toggle = onToggle ?? (() => setOwn((was) => !was));
  const finishedId = useId();
  return (
    <div data-testid={testId} className="flex min-w-0 flex-col gap-1.5">
      {/* Always drawn, even with nothing in it: an empty list above a control
          reading "show the 3 that have finished" says where they will land. */}
      <div role="list" data-testid={liveTestId} className="flex min-w-0 flex-col gap-1.5">
        <CardList rows={live} keyOf={keyOf} draw={draw} />
      </div>
      {finishedCount > 0 && (
        <>
          <Row
            gap="sm"
            inset="xs"
            radius="md"
            aria-expanded={showing}
            aria-controls={finishedId}
            data-testid="toggle-stopped-agents"
            data-showing={showing}
            onClick={toggle}
            className="text-[11px] text-muted-foreground"
          >
            {showing ? (
              <ChevronDown className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            ) : (
              <ChevronRight className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            )}
            <span className="min-w-0 truncate">{groupLabel(showing, finishedCount, finishedWord)}</span>
            {finishedMarker}
          </Row>
          {/* Closed history mounts no rows, tooltips or result text. */}
          <div
            role="list"
            id={finishedId}
            data-testid={finishedTestId}
            className={cn('min-w-0 flex-col gap-1.5', showing ? 'flex' : 'hidden')}
          >
            {showing && (
              <>
                <CardList rows={finished} keyOf={keyOf} draw={draw} />
                {finishedFooter}
              </>
            )}
          </div>
        </>
      )}
    </div>
  );
}
