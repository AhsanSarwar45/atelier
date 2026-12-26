/**
 * The user's answers to a task and to a task proposal, wherever they are given:
 * the card, the Tasks tab and the pin above the composer.
 */
'use client';

import { useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';

import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Textarea } from '@/components/ui/textarea';
import { tasks as tasksApi } from '@/lib/api';
import { cn } from '@/lib/utils';
import { PinRow } from '@/workbench/pin-row';
import type { OwnerAction, ProposalChoice, Task, TaskProposal } from '@/workbench/tasks/types';
import { WorkInArrow, WorkInLine, useWorkIn } from '@/workbench/tasks/work-in';

/** What the user can do to a task, by where it stands. */
export function ownerActions(task: Pick<Task, 'status' | 'sessionId' | 'mergePermission'>): OwnerAction[] {
  const actions: OwnerAction[] = [];
  if (task.status === 'review') actions.push('approve', 'reopen');
  if ((task.status === 'in_progress' || task.status === 'todo') && task.mergePermission) actions.push('approve_merge');
  if (task.status !== 'done' && task.status !== 'cancelled') actions.push('cancel');
  if (task.sessionId && task.status !== 'done' && task.status !== 'cancelled') actions.push('release');
  return actions;
}

function failure(e: unknown): string {
  const message = e instanceof Error ? e.message : String(e);
  return message.replace(/^API error: \d+\s*/, '');
}

/** Decisions shared by chat cards and the task detail. */
export const CARD_ACTIONS: OwnerAction[] = ['approve', 'reopen', 'approve_merge'];

export function TaskOwnerActions({ task, only, says, after, onChanged, className }: {
  task: Task;
  only?: OwnerAction[];
  /** Drawn as a pin that says this. */
  says?: string;
  /** Another action of the pin, after the answers. */
  after?: ReactNode;
  onChanged?: (task: Task, action: OwnerAction) => void;
  className?: string;
}) {
  const warningId = useId();
  const [busy, setBusy] = useState<OwnerAction | null>(null);
  const [asking, setAsking] = useState<'reopen' | 'cancel' | null>(null);
  const [words, setWords] = useState('');
  const [error, setError] = useState<string | null>(null);
  const actions = ownerActions(task).filter((a) => !only || only.includes(a));
  if (!actions.length) return says === undefined ? null : <PinRow says={says} actions={after} />;

  const act = async (action: OwnerAction, payload?: Record<string, unknown>) => {
    setBusy(action);
    setError(null);
    try {
      const { task: next } = await tasksApi.act(task.projectId, task.number, action, payload);
      setAsking(null);
      setWords('');
      onChanged?.(next, action);
    } catch (e) {
      setError(failure(e));
    } finally {
      setBusy(null);
    }
  };

  const has = (a: OwnerAction) => actions.includes(a);
  const permission = has('approve_merge') && task.mergePermission;
  const note = asking && (
    <form
      className="space-y-2"
      onSubmit={(e) => {
        e.preventDefault();
        if (!words.trim()) return;
        void act(asking, asking === 'reopen' ? { note: words.trim() } : { reason: words.trim() });
      }}
    >
      <Textarea
        autoFocus
        rows={2}
        aria-label={asking === 'reopen' ? 'Note' : 'Reason'}
        placeholder={asking === 'reopen' ? 'Note' : 'Reason'}
        value={words}
        onChange={(e) => setWords(e.target.value)}
      />
      <div className="flex gap-2">
        <Button type="submit" size="sm" variant={asking === 'cancel' ? 'destructive' : 'primary'} disabled={!words.trim()} loading={busy === asking}>
          {asking === 'reopen' ? 'Reopen' : 'Cancel task'}
        </Button>
        <Button type="button" size="sm" variant="ghost" onClick={() => { setAsking(null); setWords(''); }}>Back</Button>
      </div>
    </form>
  );
  const warning = permission && (
    <>
      <span className="text-foreground">Branch <bdi className="font-mono font-medium">{permission.branch}</bdi> has uncommitted changes.</span>{' '}
      <span className="text-muted-foreground">The agent will preserve them while merging this task.</span>
    </>
  );
  const buttons = (
    <>
      {permission && (
        <Button type="button" size="sm" aria-describedby={warningId} loading={busy === 'approve_merge'}
          onClick={() => void act('approve_merge', { requestId: permission.id })}>
          Allow merge
        </Button>
      )}
      {has('approve') && <Button type="button" size="sm" onClick={() => void act('approve')} loading={busy === 'approve'}>Approve</Button>}
      {has('reopen') && <Button type="button" size="sm" variant="outline" onClick={() => setAsking('reopen')}>Reopen</Button>}
      {has('release') && <Button type="button" size="sm" variant="outline" onClick={() => void act('release')} loading={busy === 'release'}>Release</Button>}
      {has('cancel') && <Button type="button" size="sm" variant="ghost" onClick={() => setAsking('cancel')}>Cancel task</Button>}
    </>
  );
  const problem = error && <div role="alert" className="text-xs text-destructive">{`Couldn't update task. ${error}`}</div>;
  if (says !== undefined) {
    return (
      <PinRow
        says={says}
        detail={warning && <span id={warningId}>{warning}</span>}
        actions={!note && <><div className="contents" data-testid="task-actions">{buttons}</div>{after}</>}
      >
        {note}
        {problem}
      </PinRow>
    );
  }
  return (
    <div className={cn('space-y-2', className)} data-testid="task-actions">
      {note || (
        <div className="flex flex-wrap items-center gap-2">
          {warning && <p id={warningId} className="min-w-0 flex-[1_1_15rem] text-sm [overflow-wrap:anywhere]">{warning}</p>}
          {buttons}
        </div>
      )}
      {problem}
    </div>
  );
}

/** The user's answers to a proposal, wherever it is answered from. */
export function ProposalActions({ projectId, id, sessionId, says, line = false, onAnswered, className }: {
  projectId: string;
  id: number;
  /** The chat that proposed it, whose worktree Create task starts from. */
  sessionId?: string | null;
  /** Drawn as a pin that says this. */
  says?: string;
  /** Say under the buttons where the task will start, as the card does. */
  line?: boolean;
  onAnswered?: (proposal: TaskProposal) => void;
  className?: string;
}) {
  const place = useWorkIn(`proposal:${projectId}:${id}`, sessionId);
  const [busy, setBusy] = useState<ProposalChoice | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [asking, setAsking] = useState(false);
  const [note, setNote] = useState('');
  const noteBox = useRef<HTMLTextAreaElement>(null);
  // The note box grows with what is typed, up to a cap, so a long note shows whole.
  useLayoutEffect(() => {
    const box = noteBox.current;
    if (!box) return;
    box.style.height = 'auto';
    box.style.height = `${Math.min(box.scrollHeight + 2, 240)}px`;
  }, [note, asking]);

  const answer = async (choice: ProposalChoice, words?: string) => {
    setBusy(choice);
    setError(null);
    try {
      const workIn = choice === 'create' ? place.workIn : undefined;
      const answered = words === undefined
        ? workIn ? await tasksApi.answerProposal(projectId, id, choice, undefined, workIn) : await tasksApi.answerProposal(projectId, id, choice)
        : await tasksApi.answerProposal(projectId, id, choice, words);
      setAsking(false);
      setNote('');
      onAnswered?.(answered.proposal);
    } catch (e) {
      setError(failure(e));
    } finally {
      setBusy(null);
    }
  };

  const words = asking && (
    <form
      className="space-y-2"
      data-testid="proposal-actions"
      onSubmit={(e) => {
        e.preventDefault();
        if (note.trim()) void answer('changes', note.trim());
      }}
    >
      <Textarea
        ref={noteBox}
        autoFocus
        rows={3}
        aria-label="What should change?"
        placeholder="What should change?"
        value={note}
        onChange={(e) => setNote(e.target.value)}
      />
      <div className="flex gap-2">
        <Button type="submit" size="sm" disabled={!note.trim() || busy !== null} loading={busy === 'changes'}>Send</Button>
        <Button type="button" size="sm" variant="ghost" disabled={busy !== null} onClick={() => { setAsking(false); setNote(''); }}>Back</Button>
      </div>
    </form>
  );
  const buttons = (
    <>
      {place.trees ? (
        // Create task and the menu of where its work happens, as one control.
        <ButtonGroup seam="line" className="min-w-0">
          <Button type="button" size="sm" className="min-w-0 flex-1" disabled={busy !== null} loading={busy === 'create'} onClick={() => void answer('create')}>Create task</Button>
          <WorkInArrow place={place} disabled={busy !== null} />
        </ButtonGroup>
      ) : (
        <Button type="button" size="sm" disabled={busy !== null} loading={busy === 'create'} onClick={() => void answer('create')}>Create task</Button>
      )}
      <Button type="button" size="sm" variant="outline" disabled={busy !== null} loading={busy === 'just_do_it'} onClick={() => void answer('just_do_it')}>Work without a task</Button>
      <Button type="button" size="sm" variant="outline" disabled={busy !== null} onClick={() => setAsking(true)}>Request changes</Button>
      <Button type="button" size="sm" variant="ghost" disabled={busy !== null} loading={busy === 'cancel'} onClick={() => void answer('cancel')}>Cancel</Button>
    </>
  );
  // The error wraps to the buttons' width rather than widening the box past its card.
  const problem = error && <div role="alert" className="w-0 min-w-full break-words text-xs text-destructive">{`Couldn't answer. ${error}`}</div>;
  if (says !== undefined) {
    return (
      <PinRow says={says} actions={!words && <div className="contents" data-testid="proposal-actions">{buttons}</div>}>
        {words}
        {problem}
      </PinRow>
    );
  }
  return (
    // The note takes its own full-width line when the actions sit in a row
    // beside the proposal's title.
    <div className={cn('space-y-2', asking && 'w-full basis-full', className)}>
      {words || <div className="grid grid-cols-2 gap-2 sm:flex sm:flex-wrap" data-testid="proposal-actions">{buttons}</div>}
      {line && !asking && <WorkInLine place={place} />}
      {problem}
    </div>
  );
}
