/**
 * Everything the user can be asked to answer, and the answers each is given
 * with. This is the only place they are drawn from: the cards in the
 * transcript and the Tasks tab, and the pins above the composer.
 *
 * A pin is drawn because its item says it is shown there (`waiting.ts`), never
 * because of its kind. A kind only says here how it is answered, and `PINS`
 * must name every kind, so one cannot be added without its answers. A kind
 * this window does not know is still pinned, without them.
 */
'use client';

import { useEffect, useRef, type ComponentProps, type ReactNode } from 'react';

import { Button } from '@/components/ui/button';
import { MergeRequestPin, PermissionCard, PlanProposalCard, QuestionCard } from '@/workbench/ask-cards';
import { timestampOf } from '@/workbench/item-time';
import { PinFold, PinRow } from '@/workbench/pin-row';
import { GrantBadge, grantTimeLeft, isAsking, isLive, RootGrantDetails, useRootGrant } from '@/workbench/root-access/root-grant-card';
import { ProposalActions, TaskOwnerActions } from '@/workbench/tasks/task-actions';
import type { OwnerAction, Task } from '@/workbench/tasks/types';
import { refreshWaiting, type Ask, type Waiting, type WaitingKind } from '@/workbench/waiting';

/* ------------------------------------------------------------------ answers */

/**
 * The answers to what a chat's agent asked: a permission, a question or a plan.
 * With `says` they are a pin's.
 */
export function AskAnswers({ ask, sessionId, says }: { ask: Ask; sessionId: string; says?: string }) {
  const pinned = says !== undefined;
  switch (ask.kind) {
    case 'ask':
      return (
        <PermissionCard
          sessionId={sessionId}
          askId={ask.id}
          title={ask.title}
          toolName={ask.toolName}
          options={ask.options}
          question={ask.question}
          allowText={ask.allowText}
          secret={ask.secret}
          href={ask.href}
          reason={ask.reason}
          chosen={ask.chosen}
          chosenBy={ask.chosenBy}
          sentBy={ask.parentId}
          askedBy={ask.askedBy}
          says={says}
          at={pinned ? undefined : timestampOf(ask)}
        />
      );
    case 'question':
      return <QuestionCard item={ask} sessionId={sessionId} pinned={pinned} />;
    case 'plan':
      return <PlanProposalCard item={ask} sessionId={sessionId} pinned={pinned} />;
  }
}

/** The answers to a task proposal. */
export function ProposalAnswers(props: ComponentProps<typeof ProposalActions>) {
  return <ProposalActions {...props} />;
}

/** What a root grant covers, and the answers to it. */
export function GrantAnswers(props: ComponentProps<typeof RootGrantDetails>) {
  return <RootGrantDetails {...props} />;
}

/* --------------------------------------------------------------------- pins */

interface PinProps {
  item: Waiting;
  /** The item's task, once the chat has read it. */
  task: Task | undefined;
  onOpenTask: (number: number) => void;
}

const TASK_ANSWERS: Partial<Record<WaitingKind, OwnerAction[]>> = { review: ['approve', 'reopen'], merge: ['approve_merge'] };

/** A task: its answers as its card has them, and Open for the rest of it. */
function TaskPin({ item, task, onOpenTask }: PinProps) {
  const number = item.task;
  const opens = number !== null && (
    <Button type="button" size="sm" variant="ghost" data-testid="waiting-open" onClick={() => onOpenTask(number)}>Open</Button>
  );
  if (!task) return <PinRow says={item.says} actions={opens} />;
  return <TaskOwnerActions task={task} only={TASK_ANSWERS[item.kind] ?? []} says={item.says} after={opens} onChanged={refreshWaiting} />;
}

/** A merge: a task's, or the one the chat asked for itself. */
function MergePin(props: PinProps) {
  const { merge, sessionId, says } = props.item;
  return merge && sessionId ? <MergeRequestPin request={merge} sessionId={sessionId} says={says} /> : <TaskPin {...props} />;
}

function ProposalPin({ item }: PinProps) {
  if (item.proposal === null) return <PinRow says={item.says} />;
  return <ProposalAnswers projectId={item.projectId} id={item.proposal} sessionId={item.sessionId} says={item.says} onAnswered={refreshWaiting} />;
}

function PermissionPin({ item }: PinProps) {
  if (!item.ask || !item.sessionId) return <PinRow says={item.says} />;
  return <AskAnswers ask={item.ask} sessionId={item.sessionId} says={item.says} />;
}

/** A question or a plan, which is read before it is answered. */
function AskPin({ item }: PinProps) {
  if (!item.ask || !item.sessionId) return <PinRow says={item.says} />;
  return (
    <PinFold says={item.says}>
      <AskAnswers ask={item.ask} sessionId={item.sessionId} says={item.says} />
    </PinFold>
  );
}

function GrantPin({ item, id }: { item: Waiting; id: string }) {
  const { grant, problem, read } = useRootGrant(id);
  // The grant is read more often than the list, so it can move on first: the
  // list is then read again, which takes an ended grant's pin away.
  const standing = grant ? `${grant.state}:${isAsking(grant)}` : null;
  const stood = useRef<string | null>(null);
  useEffect(() => {
    const moved = stood.current !== null && stood.current !== standing;
    stood.current = standing;
    if (moved || (grant && !isLive(grant))) refreshWaiting();
  }, [grant, standing]);
  // Folded to begin with, and folded again once what it asked is answered.
  const asking = grant ? isAsking(grant) : item.importance === 'blocking';
  const left = grant && grantTimeLeft(grant);
  return (
    <PinFold
      key={String(asking)}
      says={item.says}
      beside={grant && (
        <>
          {(grant.state !== 'waiting' || grant.approval) && <GrantBadge grant={grant} />}
          {left && <span className="shrink-0 text-xs tabular-nums text-muted-foreground">{left}</span>}
        </>
      )}
    >
      {grant ? <GrantAnswers id={id} grant={grant} read={read} /> : problem && <p role="alert" className="text-sm text-danger">{problem}</p>}
    </PinFold>
  );
}

function RootAccessPin({ item }: PinProps) {
  return item.grant ? <GrantPin item={item} id={item.grant} /> : <PinRow says={item.says} />;
}

/** How each kind is answered from its pin. */
const PINS: Record<WaitingKind, (props: PinProps) => ReactNode> = {
  review: TaskPin,
  amend: TaskPin,
  merge: MergePin,
  proposal: ProposalPin,
  permission: PermissionPin,
  question: AskPin,
  plan: AskPin,
  'root-access': RootAccessPin,
};

/** One pinned item. */
export function Pin(props: PinProps) {
  const Answered = (PINS as Partial<Record<string, (props: PinProps) => ReactNode>>)[props.item.kind] ?? TaskPin;
  return <Answered {...props} />;
}
