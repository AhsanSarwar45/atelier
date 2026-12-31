'use client';

/**
 * How many things in a project wait on the user (`waiting.ts`), drawn beside
 * the project's name wherever a project is listed and on the Tasks tab, in the
 * colour a permission question is drawn in. Nothing when nothing waits.
 */
import { Badge } from '@/components/ui/badge';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { useSizeTransition } from '@/workbench/use-size-transition';
import { counted, onTasksTab, useWaiting, waitingInProject } from '@/workbench/waiting';

export function WaitingCount({ projectId, className, header }: { projectId: string; className?: string; header?: boolean }) {
  const count = counted(waitingInProject(useWaiting(), projectId)).length;
  const slot = useSizeTransition<HTMLSpanElement>('width', count);
  const label = `${count} waiting for you`;
  const badge = count > 0 ? (
    <Tooltip label={label}>
      <Badge
        variant="warning"
        appearance="light"
        size="sm"
        shape="circle"
        data-testid="project-waiting"
        data-count={count}
        aria-label={label}
        className={cn('shrink-0 tabular-nums', className)}
      >
        {count}
      </Badge>
    </Tooltip>
  ) : null;
  // Include the flex gap in the animated width. An empty slot uses no space.
  return header ? <span ref={slot} className="-ml-1 flex shrink-0">{badge && <span className="flex pl-1">{badge}</span>}</span> : badge;
}

/**
 * How many of them are tasks and proposals, on the label of the Tasks tab,
 * which lists those first. Smaller,
 * and with no hover label: the tab is one of three in a row of words.
 */
export function TasksTabCount({ projectId }: { projectId: string }) {
  const count = counted(waitingInProject(useWaiting(), projectId)).filter(onTasksTab).length;
  const slot = useSizeTransition<HTMLSpanElement>('width', count);
  return (
    <span ref={slot} className="-ml-2 flex shrink-0">
      {count > 0 && (
        <Badge
          variant="warning"
          appearance="light"
          size="xs"
          shape="circle"
          data-testid="tab-tasks-waiting"
          data-count={count}
          aria-label={`${count} waiting for you`}
          className="ml-2 shrink-0 tabular-nums"
        >
          {count}
        </Badge>
      )}
    </span>
  );
}
