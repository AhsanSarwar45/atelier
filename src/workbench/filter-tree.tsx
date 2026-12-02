'use client';

/**
 * The control that says which kinds of message a conversation draws.
 *
 * An icon button on the chat's own toolbar, beside the one that opens every row. It
 * goes loud the moment anything is switched off, because a reader who has
 * forgotten they filtered a conversation is reading a conversation with holes in
 * it and no way of knowing (bw-qdim.5).
 *
 * Every line in the panel carries three things: a switch that reads on, off or
 * on-in-part, the kind's name in their words, and how many rows of THIS
 * conversation it matches — the count is what lets them see the cost of turning
 * something off before they turn it off, and what tells them a group is empty
 * here without opening it.
 */
import { useMemo, useState, type ReactNode } from 'react';

import { ChevronRight, ListFilter } from 'lucide-react';

import { ToolButton } from '@/components/shell';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Popover, PopoverAnchor, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Row } from '@/components/ui/row';
import { cn } from '@/lib/utils';
import {
  audienceKind,
  COMMANDS,
  flip,
  switchOf,
  treeOf,
  type KindId,
  type KindNode,
} from '@/workbench/message-filter';
import type { TranscriptItem } from '@/workbench/use-session';

interface TreeProps {
  items: TranscriptItem[];
  off: ReadonlySet<KindId>;
  onChange: (off: ReadonlySet<KindId>) => void;
}

/**
 * The tree itself. Commands arrives folded: it is the longest group and the one
 * a reader opens on purpose, and unfolded it pushes everything below it off the
 * panel. The machine's own side arrives folded for the same reason and one
 * more — it is switched off to begin with, so it is a drawer of things they have
 * already said they do not want to read (bw-6jq5).
 */
export function KindTree({ items, off, onChange }: TreeProps) {
  const [folded, setFolded] = useState<ReadonlySet<KindId>>(
    () => new Set([COMMANDS, audienceKind('machine')]),
  );
  const fold = (id: KindId) =>
    setFolded((was) => {
      const next = new Set(was);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const tree = treeOf(items);

  return (
    <div role="tree" aria-label="Kinds of message" data-testid="kind-tree" className="flex flex-col">
      {tree.map((node) => (
        <Line
          key={node.id}
          node={node}
          depth={0}
          off={off}
          folded={folded}
          onFold={fold}
          onFlip={(target) => onChange(flip(off, target, tree))}
        />
      ))}
    </div>
  );
}

function Line({
  node,
  depth,
  off,
  folded,
  onFold,
  onFlip,
}: {
  node: KindNode;
  depth: number;
  off: ReadonlySet<KindId>;
  folded: ReadonlySet<KindId>;
  onFold: (id: KindId) => void;
  onFlip: (node: KindNode) => void;
}) {
  const state = switchOf(node, off);
  const shut = folded.has(node.id);
  const branch = node.children.length > 0;
  // Five levels deep at the bottom of the status tree — you, the agent, status,
  // who it is for, how bad it is, the kind itself — so the step is small enough
  // that the last of them still has room for its name (bw-6jq5).
  const indent = `${depth * 0.85 + 0.25}rem`;

  return (
    <>
      <div
        role="treeitem"
        aria-expanded={branch ? !shut : undefined}
        aria-selected={state !== 'off'}
        data-testid="kind-line"
        data-kind={node.id}
        data-state={state}
        data-count={node.count}
        className="flex items-center gap-1.5 rounded px-1 py-1 text-sm hover:bg-surface-overlay"
        style={{ paddingLeft: indent }}
      >
        {branch ? (
          <Button
            type="button"
            variant="dim"
            size="2xs"
            mode="icon"
            data-testid="kind-fold"
            aria-label={shut ? `Show what is under ${node.label}` : `Fold ${node.label}`}
            onClick={() => onFold(node.id)}
          >
            <ChevronRight className={cn('size-3.5 transition-transform', !shut && 'rotate-90')} />
          </Button>
        ) : (
          <span className="size-3.5 shrink-0" />
        )}

        <Checkbox
          data-testid="kind-switch"
          checked={state === 'half' ? 'indeterminate' : state === 'on'}
          aria-label={node.label}
          onCheckedChange={() => onFlip(node)}
        />
        <Row look="quiet" gap="md" inset="none" onClick={() => onFlip(node)} className="flex-1">
          <span className={cn('truncate', state === 'off' && 'text-t-tertiary')}>{node.label}</span>
          {/* The count sits at the far end so the numbers line up and the eye
              can run down them; a kind this conversation never used says 0
              rather than hiding, which is itself the answer to "where is it?" */}
          <span data-testid="kind-count" className="ml-auto pl-2 tabular-nums text-xs text-t-tertiary">
            {node.count}
          </span>
        </Row>
      </div>

      {branch &&
        !shut &&
        node.children.map((child) => (
          <Line
            key={child.id}
            node={child}
            depth={depth + 1}
            off={off}
            folded={folded}
            onFold={onFold}
            onFlip={onFlip}
          />
        ))}
    </>
  );
}

/** The toolbar button, and the panel it opens. On a phone the button is
 *  another one (the More tools menu), so the panel can be opened from outside
 *  and placed against `anchor` instead. */
export function KindFilter({ items, off, onChange, open, onOpenChange, anchor }: TreeProps & {
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  anchor?: ReactNode;
}) {
  const filtered = off.size > 0;
  // The rows it counts change with every one added; the button does not, and
  // its tooltip is most of what a redraw of it costs (bw-j29w).
  const button = useMemo(() => (
    <PopoverTrigger asChild>
      <ToolButton
        icon={<ListFilter />}
        label={filtered ? 'Some kinds of message are hidden' : 'Which kinds of message show'}
        emphasis="quiet"
        className={cn('h-10 w-10 sm:h-8 sm:w-8', filtered && 'text-primary')}
        data-testid="open-kind-filter"
        data-filtered={filtered}
      />
    </PopoverTrigger>
  ), [filtered]);
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      {anchor ? <PopoverAnchor asChild>{anchor}</PopoverAnchor> : button}
      <PopoverContent align="start" className="w-72 p-2" data-testid="kind-filter-panel">
        <KindTree items={items} off={off} onChange={onChange} />
        <Row
          inset="sm"
          radius="md"
          data-testid="show-every-kind"
          disabled={!filtered}
          onClick={() => onChange(new Set())}
          className="mt-2 text-xs text-t-tertiary"
        >
          Show every kind
        </Row>
      </PopoverContent>
    </Popover>
  );
}

/**
 * What the conversation says when the filter has left nothing standing.
 *
 * A reader who switches their last kind off is looking at an empty window, and
 * without this they have no way of telling a filtered conversation from a broken
 * one — so it says which it is, and puts everything back in one click.
 */
export function NothingShowing({ hidden, onShowAll }: { hidden: number; onShowAll: () => void }) {
  return (
    <div data-testid="nothing-showing" className="m-auto flex flex-col items-center gap-2 py-8 text-center">
      <p className="text-sm text-t-tertiary">
        {hidden === 1 ? 'The one row here is switched off.' : `All ${hidden} rows here are switched off.`}
      </p>
      <Button size="xs" variant="outline" data-testid="show-every-kind-back" onClick={onShowAll}>
        Show every kind
      </Button>
    </div>
  );
}
