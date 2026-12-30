'use client';

/**
 * One line in a chat for each change to a task after it was created
 * (docs/tasks.md, "Front end"): an icon, the task's number and what happened,
 * e.g. `Checked “Button works” — met`. Only the create card shows the plan.
 *
 * While a finished task waits for the user's review, its buttons sit on the
 * line, and once the line is unfolded, after what they decide on. A plan
 * change applies at once: it unfolds to its diff and what it may weaken, with
 * Undo change while it is still the latest. A finished task unfolds to what
 * it came to, a visual check to its images.
 * Clicking the line opens the task's detail in the Tasks tab; Back returns
 * to the chat.
 */
import { useMemo, useState, type MouseEvent, type ReactNode } from 'react';

import {
  AlertTriangle, Ban, Check, ChevronDown, CircleCheckBig, Hand, LogOut, PencilLine, Play, RotateCcw, type LucideIcon,
} from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { tasks as tasksApi } from '@/lib/api';
import { reveal, useMotionChange } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { useTaskCompletion } from '@/workbench/chat-motion';
import { useLiveSessions } from '@/workbench/live';
import { tallyLine } from '@/workbench/tasks/checks';
import { openTaskDetail } from '@/workbench/tasks/open-task';
import { diffLine, planDiff, same, type PlanDiff } from '@/workbench/tasks/plan-diff';
import { ITEM_LISTS, VISUAL_TYPES, entryOutcome, itemProgress, itemText, recordedEntries, shapeOf } from '@/workbench/tasks/progress';
import { CARD_ACTIONS, TaskOwnerActions } from '@/workbench/tasks/task-actions';
import { AmendDiff, DoneSummary, ShotPair, countsLine } from '@/workbench/tasks/task-card';
import type { OwnerAction, Task, TaskEventDetail } from '@/workbench/tasks/types';
import { useLiveTask } from '@/workbench/tasks/use-tasks';

type Loose = Record<string, unknown>;
const rec = (value: unknown): Loose => (typeof value === 'object' && value !== null && !Array.isArray(value) ? value as Loose : {});
const list = (value: unknown): Loose[] => (Array.isArray(value) ? value.map(rec) : []);
const str = (value: unknown): string => (typeof value === 'string' ? value : typeof value === 'number' ? String(value) : '');

/** Cards printed before review IDs were added only have the submitted result. */
function sameReview(printed: Task, now: Task): boolean {
  return printed.review && now.review
    ? printed.review.submission === now.review.submission
    : same(now.result, printed.result);
}

/** Only the current review or merge request can receive a decision. */
export function waitsOnOwner(event: string, printed: Task, now: Task): boolean {
  if (event !== 'done') return false;
  if (printed.mergePermission) return printed.mergePermission.id === now.mergePermission?.id;
  return printed.status === 'review' && (now.status === 'review' || !!now.mergePermission) && sameReview(printed, now);
}

/**
 * Whether the user can still undo the plan change this row tells of: the
 * task's plan is still the one it made, and the task is not finished.
 */
export function undoable(event: string, printed: Task, now: Task, detail: TaskEventDetail): boolean {
  return event === 'amend' && detail.previous !== undefined && same(now.plan, printed.plan)
    && !['done', 'cancelled', 'review'].includes(now.status);
}

/** How a change was answered by the user, once it was. */
export function answer(event: string, printed: Task, now: Task, detail: TaskEventDetail = {}, decision?: OwnerAction): string {
  if (event === 'amend' && detail.previous !== undefined && !same(now.plan, printed.plan) && same(now.plan, detail.previous)) {
    return 'Undone';
  }
  if (event === 'done' && printed.status === 'review') {
    if (!sameReview(printed, now)) return 'Reopened';
    if (now.status === 'done' || now.review?.approved || now.mergePermission || decision === 'approve_merge') return 'Approved';
    if (now.status !== 'review') return 'Reopened';
  }
  return '';
}

const ICON: Record<string, LucideIcon> = {
  start: Play, unblock: Play, check: Check, block: AlertTriangle, amend: PencilLine, done: CircleCheckBig,
  cancel: Ban, take: Hand, approve: CircleCheckBig, reopen: RotateCcw, undo_amend: RotateCcw, release: LogOut,
};

/** The checked item's name and outcome, from what the change recorded or else from the task. */
function checked(task: Task, detail: TaskEventDetail): { name: string; met: boolean | null; reason: string } | null {
  const id = str(detail.item);
  if (!id) return null;
  const type = shapeOf(task);
  const lists = ITEM_LISTS[type];
  const item = lists ? list(rec(task.plan)[lists.plan]).find((row) => str(row.id) === id) : undefined;
  const required = list(rec(task.plan).requirements).find((row) => str(row.id) === id);
  const name = (item && itemText(type, item)) || (required && str(required.text)) || id;
  const entry = recordedEntries(task).get(id);
  const outcome = item && entry ? entryOutcome(type, item, entry) : null;
  const met = typeof detail.met === 'boolean' ? detail.met : outcome ? outcome.state === 'met' : null;
  return { name, met, reason: str(detail.reason) || (outcome?.state === 'missed' ? outcome.note : '') };
}

/** A plan change counted, for a line whose diff is open under it: `+1 / −1 / 1 changed`. */
export function diffCounts(diff: PlanDiff): string {
  const parts: string[] = [];
  if (diff.added.length) parts.push(`+${diff.added.length}`);
  if (diff.removed.length) parts.push(`−${diff.removed.length}`);
  if (diff.changed.length) parts.push(`${diff.changed.length} changed`);
  if (diff.fields.length) parts.push(`${diff.fields.length} ${diff.fields.length === 1 ? 'field' : 'fields'} changed`);
  return parts.join(' / ') || 'no change';
}

/**
 * What the line says, for the task as it was printed. `unfolded` when what it
 * changed is open under it, so the line counts rather than repeats it.
 */
export function eventText(event: string, task: Task, detail: TaskEventDetail = {}, unfolded = false): string {
  switch (event) {
    case 'start': return 'Started';
    case 'unblock': return 'Unblocked';
    case 'take': return 'Assigned to this chat';
    case 'release': return 'Released';
    case 'note': return str(detail.text) ? `Note: ${str(detail.text)}` : 'Note added';
    case 'approve': return 'Approved';
    case 'undo_amend': return 'Plan change undone';
    case 'check': {
      const item = checked(task, detail);
      if (!item) return 'Checked a plan item';
      // A checked item reports its tally: "2 of 3 checks pass", and why the rest fail.
      const total = typeof detail.total === 'number' ? detail.total : null;
      if (total !== null) {
        const passed = typeof detail.passed === 'number' ? detail.passed : 0;
        const said = tallyLine({ passed, total, ran: true });
        if (item.met) return `Checked “${item.name}” — met, ${said}`;
        return `Checked “${item.name}” — ${said}${item.reason ? `: ${item.reason}` : ''}`;
      }
      const outcome = item.met === null ? '' : item.met ? ' — met' : ` — missed${item.reason ? `: ${item.reason}` : ''}`;
      return `Checked “${item.name}”${outcome}`;
    }
    case 'block': {
      const cause = str(detail.cause) || task.blocked?.cause || '';
      return cause ? `Blocked: ${cause}` : 'Blocked';
    }
    case 'amend': {
      if (detail.previous === undefined) return 'Plan changed';
      const diff = planDiff(shapeOf(task), detail.previous, task.plan);
      return `Plan changed: ${unfolded ? diffCounts(diff) : diffLine(diff)}`;
    }
    case 'done': {
      const counts = countsLine(itemProgress(task));
      const head = task.status === 'review' ? 'Done, ready for review' : 'Done';
      return counts ? `${head} · ${counts}` : task.unmetCriteria ? `${head} · with unmet criteria` : head;
    }
    case 'cancel': {
      const reason = str(detail.reason) || task.cancelReason || '';
      return reason ? `Cancelled: ${reason}` : 'Cancelled';
    }
    case 'reopen': {
      const note = str(detail.note);
      return note ? `Reopened: ${note}` : 'Reopened';
    }
    default: return event;
  }
}

/** Open the result while a review or merge decision is pending. */
export function rowOpensByDefault(event: string, waiting: boolean): boolean {
  return event === 'done' && waiting;
}

export function TaskEventRow({ task: printed, event, detail = {} }: { task: Task; event: string; detail?: TaskEventDetail }) {
  const live = useLiveTask(printed);
  const [acted, setActed] = useState<{ task: Task; action: OwnerAction } | null>(null);
  const local = acted && acted.task.updatedAt >= live.updatedAt ? acted : null;
  const now = local?.task ?? live;
  const waiting = waitsOnOwner(event, printed, now);
  const completion = useTaskCompletion(`${printed.projectId}/${printed.number}`, now.status === 'done',
    event === 'done' && sameReview(printed, now) && (live !== printed || !!local));
  const [open, setOpen] = useState(() => rowOpensByDefault(event, waiting));
  const sessions = useLiveSessions();
  const cwd = (printed.sessionId ? sessions.find((s) => s.id === printed.sessionId)?.cwd : null) ?? null;
  const answered = answer(event, printed, now, detail, local?.action);
  useMotionChange(`${printed.projectId}/${printed.number}/${printed.review?.submission}`, live !== printed || local ? answered : null, previous => {
    if (previous === '' && answered === 'Reopened') reveal(completion.current?.querySelector('[data-slot="badge"]'), 'reopen-task', 16, 0);
  });
  const text = useMemo(() => {
    if (waiting && now.mergePermission) return 'Waiting for merge permission';
    if (event === 'done' && (printed.mergePermission || answered === 'Approved')) {
      if (now.status === 'done') return eventText(event, now, detail, open);
      if (now.status === 'in_progress' || now.status === 'todo') return 'Awaiting merge';
    }
    return eventText(event, printed, detail, open);
  }, [event, printed, now, answered, waiting, detail, open]);
  const item = event === 'check' ? checked(printed, detail) : null;
  const Icon = item?.met === false ? AlertTriangle : ICON[event] ?? Check;
  const warn = event === 'block' || (event === 'check' && item?.met === false) || (event === 'done' && printed.unmetCriteria);

  // What the line unfolds to, if anything.
  let more: ReactNode = null;
  if (event === 'amend' && detail.previous !== undefined) {
    const weakens = Array.isArray(detail.weakens) ? detail.weakens.map(str).filter(Boolean) : [];
    more = (
      <div className="space-y-2">
        <AmendDiff type={shapeOf(printed)} plan={detail.previous} amend={printed.plan} reason={str(detail.reason) || null} />
        {weakens.length > 0 && (
          <div data-testid="task-amend-weakens" className="text-sm">
            <span className="text-muted-foreground">May weaken the approved checks: </span>{weakens.join('; ')}
          </div>
        )}
      </div>
    );
  } else if (event === 'done' && printed.result) {
    // The result as printed, with the merge state as it is now.
    more = <DoneSummary task={sameReview(printed, now) ? { ...printed, merged: now.merged } : printed} cwd={cwd} counted />;
  } else if (event === 'block' && str(detail.needed_to_resume)) {
    more = <div className="text-sm"><span className="text-muted-foreground">Required to unblock: </span>{str(detail.needed_to_resume)}</div>;
  } else if (event === 'check' && VISUAL_TYPES.has(shapeOf(printed)) && item) {
    const entry = recordedEntries(printed).get(str(detail.item));
    if (entry) more = <ShotPair name={item.name} before={str(entry.before) || undefined} after={str(entry.after)} reference={str(entry.reference) || undefined} cwd={cwd} inline />;
  }

  // A bare label (Started, Approved) sits on the task's own line rather than on a line of its own.
  const short = !more && !waiting && text.length <= 28;
  // The user's buttons: after what they decide on when it is open, on the line when it is folded.
  const buttons = waiting
    ? <TaskOwnerActions task={now} only={CARD_ACTIONS} onChanged={(task, action) => setActed({ task, action })}
        className={now.mergePermission ? 'border-t border-border/60 pt-2' : 'flex justify-end'} />
    : undoable(event, printed, now, detail)
      ? <UndoChange task={now} onChanged={(task) => setActed({ task, action: 'undo_amend' })} /> : null;
  const unfolded = open && !!more;
  // A click anywhere on the line opens the task, except on its buttons.
  const openFromLine = (e: MouseEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest('button, a, textarea, input, form')) return;
    openTaskDetail(printed.number);
  };

  return (
    <Panel ref={completion} inset="none" data-testid="task-event" data-event={event} data-task={printed.number} data-waiting={waiting ? 'yes' : 'no'}
      className="my-1 max-w-4xl">
      {/* The line's own button is the keyboard way in; the rest of the line is a bigger target for a pointer. */}
      <div className="cursor-pointer space-y-1 px-3 py-1.5" onClick={openFromLine}>
        {/* Which task, always: the icon, number and title, with the chevron at the end when there is more. */}
        <div className="flex min-h-6 min-w-0 items-center gap-2">
          <Icon aria-hidden className={cn('size-4 shrink-0', warn ? 'text-[var(--color-warning-accent)]'
            : event === 'done' || event === 'approve' || (event === 'check' && item?.met) ? 'text-[var(--color-success-accent)]' : 'text-muted-foreground')} />
          {short && <span data-testid="task-event-text" className="shrink-0 text-sm">{text}</span>}
          <span className="shrink-0 font-mono text-xs text-muted-foreground">#{printed.number}</span>
          {short ? (
            <Button type="button" variant="ghost" size="inherit" data-testid="task-event-open" onClick={() => openTaskDetail(printed.number)}
              className="block min-w-0 flex-1 truncate text-left text-sm font-normal text-muted-foreground hover:bg-transparent hover:underline">
              {printed.title}
            </Button>
          ) : <span data-testid="task-event-title" className="min-w-0 flex-1 truncate text-sm text-muted-foreground">{printed.title}</span>}
          {answered && <Badge variant="secondary" appearance="light" size="sm" data-testid="task-event-answer" className="shrink-0"><span>{answered}</span></Badge>}
          {more && (
            <Button type="button" variant="ghost" size="none" data-testid="task-event-toggle" aria-expanded={open}
              aria-label={open ? 'Hide details' : 'Show details'} className="-my-1 size-6 shrink-0 text-muted-foreground" onClick={() => setOpen((o) => !o)}>
              <ChevronDown aria-hidden className={cn('size-4 transition-transform', open && 'rotate-180')} />
            </Button>
          )}
        </div>
        {/* What happened, under it across the card's whole width, when it is more than a word or two. */}
        {!short && (
          <Button type="button" variant="ghost" size="inherit" data-testid="task-event-open"
            onClick={() => openTaskDetail(printed.number)}
            className="block h-auto w-full whitespace-normal text-left text-sm font-normal hover:bg-transparent hover:underline">
            <span data-testid="task-event-text" className="break-words">{text}</span>
          </Button>
        )}
        {!unfolded && buttons}
      </div>
      {unfolded && (
        <div data-testid="task-event-more" className="space-y-2 border-t border-border/60 px-3 py-2">
          {more}
          {buttons}
        </div>
      )}
    </Panel>
  );
}

/** Undo change: puts the plan back as it was before the agent's last change. */
function UndoChange({ task, onChanged }: { task: Task; onChanged: (task: Task) => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const undo = async () => {
    setBusy(true);
    setError(null);
    try {
      const { task: next } = await tasksApi.act(task.projectId, task.number, 'undo_amend', undefined);
      onChanged(next);
    } catch (e) {
      setError((e instanceof Error ? e.message : String(e)).replace(/^API error: \d+\s*/, ''));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-wrap items-center justify-end gap-2">
      {error && <span role="alert" className="text-xs text-destructive">{`Couldn't undo the change. ${error}`}</span>}
      <Button type="button" size="sm" variant="outline" onClick={() => void undo()} loading={busy}>Undo change</Button>
    </div>
  );
}
