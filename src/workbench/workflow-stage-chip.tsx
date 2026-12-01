'use client';

import { useSyncExternalStore } from 'react';

import { Workflow } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';
import { onWorkbench } from '@/workbench/live-wire';

/** Where a workflow chat's run is: its workflow, its stage and how far along. */
export interface WorkflowStage {
  run: string;
  workflow: string;
  stage: string;
  step: number | null;
  steps: number;
  status: string;
}

type Stages = Record<string, WorkflowStage>;

/**
 * Whether a frame on the `workbench` feed means workflow runs must be read
 * again: the server says a run of `projectPath` changed (any project when it
 * is not given), or the feed came back and sent its snapshot, so a change
 * made while it was down would otherwise be missed.
 */
export function runsChangedIn(data: string, projectPath?: string): boolean {
  if (!data.includes('workflowRuns.changed') && !data.includes('"snapshot"')) return false;
  try {
    const frame = JSON.parse(data) as { type?: unknown; kind?: unknown; projectPath?: unknown };
    if (frame.kind === 'snapshot') return true;
    const changed = frame.type === 'workflowRuns.changed' || frame.kind === 'workflowRuns.changed';
    return changed && (projectPath === undefined || frame.projectPath === projectPath);
  } catch {
    return false;
  }
}

// One read for every chat on screen, however many rows and headers ask: the
// rail and the open chat share it. The server says on the feed when a run
// changes, so it is read again only then, not on a timer.
let stages: Stages = {};
const listeners = new Set<() => void>();
let unfollow: (() => void) | null = null;

async function load() {
  try {
    const response = await request('/api/workbench/workflow-stages');
    if (!response.ok) return;
    const answer = (await response.json()) as { chats?: Stages };
    stages = answer.chats ?? {};
  } catch {
    // Kept as it was: the next change reads again.
    return;
  }
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (unfollow === null) {
    void load();
    let missed = false;
    unfollow = onWorkbench({
      frame: (data) => {
        if (missed || runsChangedIn(data)) {
          missed = false;
          void load();
        }
      },
      dropped: () => { missed = true; },
    });
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && unfollow !== null) {
      unfollow();
      unfollow = null;
    }
  };
}

/** The stage chat `sessionId`'s workflow run is on; null for any other chat. */
export function useWorkflowStage(sessionId: string | null | undefined): WorkflowStage | null {
  return useSyncExternalStore(
    subscribe,
    () => (sessionId ? stages[sessionId] ?? null : null),
    () => null,
  );
}

/** What pointing at the badge says: the workflow and how far along the run is. */
export function stageLabel(stage: WorkflowStage): string {
  const along = stage.step ? `, stage ${stage.step} of ${stage.steps}` : '';
  return `${stage.workflow} workflow${along}`;
}

/** The stage a workflow chat's run is on, in the chat's badge bar and on its row. */
export function WorkflowStageChip({ stage, testId, className }: { stage: WorkflowStage; testId: string; className?: string }) {
  return (
    <Tooltip label={stageLabel(stage)}>
      <Badge
        variant="info"
        appearance="light"
        size="sm"
        shape="circle"
        data-testid={testId}
        data-run={stage.run}
        className={cn('min-w-0 gap-1', className)}
      >
        <Workflow className="size-3 shrink-0" aria-hidden="true" />
        <span className="min-w-0 truncate">{stage.stage}</span>
      </Badge>
    </Tooltip>
  );
}
