/**
 * Root access where the agent asked for it, in the transcript: one line. It
 * opens to the whole grant, which is how a grant that has ended is read. While
 * a grant waits or is live it is also pinned above the composer
 * (`decisions.tsx`).
 */
'use client';

import { useState } from 'react';

import { ChevronDown, ChevronRight } from 'lucide-react';

import { Panel } from '@/components/ui/panel';
import { Row } from '@/components/ui/row';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { GrantAnswers } from '@/workbench/decisions';
import { GrantBadge, GrantIcon, grantTimeLeft, useRootGrant } from '@/workbench/root-access/root-grant-card';

export function RootGrantLine({ id }: { id: string }) {
  const { grant, problem, read } = useRootGrant(id);
  const [open, setOpen] = useState(false);
  const left = grant && grantTimeLeft(grant);
  return (
    <Panel inset="none" data-testid="chat-widget" data-widget="root-grant-line" className="my-1 max-w-4xl overflow-hidden">
      <Row gap="md" data-testid="root-grant-line" aria-expanded={open} disabled={!grant} onClick={() => setOpen((o) => !o)}
        className={cn('min-h-9', !grant && 'cursor-default')}>
        {open ? <ChevronDown className="h-3.5 w-3.5 shrink-0" /> : <ChevronRight className="h-3.5 w-3.5 shrink-0" />}
        {grant && <GrantIcon grant={grant} />}
        <span className="shrink-0 text-xs font-medium uppercase tracking-wide text-muted-foreground">Root access</span>
        {grant ? (
          <>
            <span className="min-w-0 flex-1 truncate text-sm text-foreground">{grant.title}</span>
            <GrantBadge grant={grant} />
            {left && <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{left}</span>}
          </>
        ) : problem ? <span role="alert" className="min-w-0 truncate text-sm text-danger">{problem}</span> : <Spinner />}
      </Row>
      {open && grant && (
        <div className="border-t border-border/60 px-3 py-3">
          <GrantAnswers id={id} grant={grant} read={read} />
        </div>
      )}
    </Panel>
  );
}
