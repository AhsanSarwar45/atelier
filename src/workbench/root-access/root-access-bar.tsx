/**
 * Root access in a chat, where it stays in view.
 *
 * A grant an agent asks for is live for up to hours, and the commands it runs
 * keep adding to it. Drawn where the agent asked, it scrolled away with the
 * transcript. So a chat's live grants (waiting or approved) sit in a bar under
 * the chat's top bar, beside the Tasks bar and built the same way, and the
 * transcript keeps one line where the agent asked.
 *
 * A grant waiting for the user opens itself, so Approve is in view; once it
 * is answered it folds to one line with its state and time left.
 */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

import { ChevronDown, ChevronRight } from 'lucide-react';

import { Panel } from '@/components/ui/panel';
import { Row } from '@/components/ui/row';
import { Separator } from '@/components/ui/separator';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import type { TranscriptItem } from '@/workbench/fold';
import {
  GrantBadge, GrantIcon, grantTimeLeft, isAsking, isLive, RootGrantDetails, useRootGrant, type RootGrant,
} from '@/workbench/root-access/root-grant-card';

/** The grants a chat's agent asked for, oldest first, each once. */
export function grantIdsIn(items: readonly TranscriptItem[]): string[] {
  const ids: string[] = [];
  const add = (widgets: readonly { type: string; id?: unknown }[] | undefined) => {
    for (const widget of widgets ?? []) {
      if (widget.type === 'root-grant' && typeof widget.id === 'string' && !ids.includes(widget.id)) ids.push(widget.id);
    }
  };
  for (const item of items) {
    if (item.kind === 'tool') add(item.presented);
    if (item.kind === 'message') add(item.widgets);
  }
  return ids;
}

/** One grant's line: its shield, title, state and time left. */
function GrantLine({ grant }: { grant: RootGrant }) {
  const left = grantTimeLeft(grant);
  return (
    <>
      <GrantIcon grant={grant} />
      <span className="shrink-0 text-xs font-medium uppercase tracking-wide text-muted-foreground">Root access</span>
      <span className="min-w-0 flex-1 truncate text-sm text-foreground">{grant.title}</span>
      <GrantBadge grant={grant} />
      {left && <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{left}</span>}
    </>
  );
}

/** One live grant in the bar: its line, and what it covers when opened. */
function BarGrant({ id, first, onLive }: { id: string; first: boolean; onLive: (id: string, live: boolean) => void }) {
  const { grant, read } = useRootGrant(id);
  const asking = grant ? isAsking(grant) : false;
  const [open, setOpen] = useState(asking);
  const wasAsking = useRef(asking);
  const live = !!grant && isLive(grant);

  useEffect(() => onLive(id, live), [id, live, onLive]);
  useEffect(() => {
    // A grant that starts asking opens; once it is answered it folds.
    if (asking !== wasAsking.current) setOpen(asking);
    wasAsking.current = asking;
  }, [asking]);

  if (!grant || !live) return null;
  return (
    <div data-grant={id} data-state={grant.state}>
      {!first && <Separator />}
      <Row gap="md" aria-expanded={open} onClick={() => setOpen((o) => !o)} className="min-h-9">
        {open ? <ChevronDown className="h-3.5 w-3.5 shrink-0" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0" />}
        <GrantLine grant={grant} />
      </Row>
      {open && (
        <div className="px-3 pb-3 pt-1">
          <RootGrantDetails id={id} grant={grant} read={read} titled={false} />
        </div>
      )}
    </div>
  );
}

/** The chat's live grants, pinned under the chat's top bar. Draws nothing when there are none. */
export function RootAccessBar({ ids }: { ids: readonly string[] }) {
  const [live, setLive] = useState<ReadonlySet<string>>(new Set());
  const onLive = useCallback((id: string, isOn: boolean) => {
    setLive((now) => {
      if (now.has(id) === isOn) return now;
      const next = new Set(now);
      if (isOn) next.add(id); else next.delete(id);
      return next;
    });
  }, []);
  if (ids.length === 0) return null;
  const firstLive = ids.find((id) => live.has(id));
  return (
    <div hidden={live.size === 0} className="border-b border-border/60 px-4 py-2" aria-live="polite">
      <Panel data-testid="root-access-bar" inset="none" className="overflow-hidden">
        {ids.map((id) => <BarGrant key={id} id={id} first={id === firstLive} onLive={onLive} />)}
      </Panel>
    </div>
  );
}

/**
 * Where the agent asked, in the transcript: one line. It opens to the whole
 * grant, which is how a grant that has ended is read once it leaves the bar.
 */
export function RootGrantLine({ id }: { id: string }) {
  const { grant, problem, read } = useRootGrant(id);
  const [open, setOpen] = useState(false);
  return (
    <Panel inset="none" data-testid="chat-widget" data-widget="root-grant-line" className="my-1 max-w-4xl overflow-hidden">
      <Row gap="md" data-testid="root-grant-line" aria-expanded={open} disabled={!grant} onClick={() => setOpen((o) => !o)}
        className={cn('min-h-9', !grant && 'cursor-default')}>
        {open ? <ChevronDown className="h-3.5 w-3.5 shrink-0" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0" />}
        {grant ? <GrantLine grant={grant} /> : (
          <>
            <span className="shrink-0 text-xs font-medium uppercase tracking-wide text-muted-foreground">Root access</span>
            {problem ? <span role="alert" className="min-w-0 truncate text-sm text-danger">{problem}</span> : <Spinner />}
          </>
        )}
      </Row>
      {open && grant && (
        <div className="border-t border-border/60 px-3 py-3">
          <RootGrantDetails id={id} grant={grant} read={read} titled={false} />
        </div>
      )}
    </Panel>
  );
}
