/**
 * The queued messages for a chat.
 *
 * A queued message is not part of the conversation and is deliberately not
 * rendered as one: it sits between the transcript and the message input, so it
 * stays visible while the agent works rather than scrolling away with the
 * response it is queued behind. Each one has three actions (send now, edit,
 * delete), because a queue you cannot change is worse than no queue at all
 * (bw-r54j.5).
 *
 * Nothing in here knows which provider the chat runs on. The queue is the
 * app's, and the same row is drawn for every provider.
 */
'use client';

import { useState } from 'react';

import { ArrowUp, ChevronDown, Pencil, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { useArrival } from '@/workbench/chat-motion';
import type { QueuedMessage } from '@/workbench/protocol';

/**
 * The status label for a queued message's position in the queue.
 *
 * A chat that was stopped, failed or went dormant does not send queued
 * messages by itself: the message stays queued until the user sends it, and
 * showing it as sending would be wrong (bw-fhyi).
 */
export function queuedLabel(at: number, working: boolean, stopped = false): string {
  if (stopped) return at === 0 ? 'Queued (chat stopped)' : `Queued · #${at + 1}`;
  if (!working) return 'Sending…';
  return at === 0 ? 'Up next' : `Queued · #${at + 1}`;
}

/** Whether a waiting line is one Atelier or another chat left (it carries
 *  `from`), with nothing attached: such lines next to each other go to the
 *  agent as one message when the turn ends (registry.rs, `drain_queue`). */
function sentOnItsOwn(message: QueuedMessage): boolean {
  return Boolean(message.from) && message.images.length === 0 && !Array.isArray(message.parts);
}

/** What the queue draws: a line, or lines that go as one message. */
export type QueuedCard = { lines: QueuedMessage[] };

/** The waiting lines as cards, in order: each run of two or more lines from
 *  Atelier or other chats is one card, as it is one message to the agent. */
export function queuedCards(messages: QueuedMessage[]): QueuedCard[] {
  const cards: QueuedCard[] = [];
  for (const message of messages) {
    const last = cards[cards.length - 1];
    if (last && sentOnItsOwn(message) && sentOnItsOwn(last.lines[last.lines.length - 1])) last.lines.push(message);
    else cards.push({ lines: [message] });
  }
  return cards;
}

/** The label of lines that go as one message, as the server names them:
 *  `7 messages: Message from chat "a" (×6), Worker "b" finished`. */
export function combinedLabel(lines: QueuedMessage[]): string {
  const counts = new Map<string, number>();
  for (const line of lines) {
    const label = line.from?.label || 'Message';
    counts.set(label, (counts.get(label) ?? 0) + 1);
  }
  const named = [...counts].map(([label, count]) => (count > 1 ? `${label} (×${count})` : label));
  return `${lines.length} messages: ${named.join(', ')}`;
}

type Actions = {
  onPush: (message: QueuedMessage) => void;
  onEdit: (message: QueuedMessage) => void;
  onDrop: (message: QueuedMessage) => void;
  busyId: string | null;
};

export function QueuedMessages({
  messages,
  working,
  stopped = false,
  onPush,
  onEdit,
  onDrop,
  busyId,
}: {
  messages: QueuedMessage[];
  /** Whether the chat is still working, which is what the queue waits on. */
  working: boolean;
  /** Whether the chat has stopped, so nothing is sent until the user sends it. */
  stopped?: boolean;
  onPush: (message: QueuedMessage) => void;
  onEdit: (message: QueuedMessage) => void;
  onDrop: (message: QueuedMessage) => void;
  /** The message a click is already in flight for, so it cannot be clicked twice. */
  busyId: string | null;
}) {
  if (messages.length === 0) return null;
  const actions = { onPush, onEdit, onDrop, busyId };
  return (
    <div data-testid="queued-messages" className="mx-auto mb-2 flex w-full max-w-[110ch] flex-col gap-1.5 px-4">
      {queuedCards(messages).map((card, at) =>
        card.lines.length === 1 ? (
          <QueuedRow
            key={card.lines[0].id}
            message={card.lines[0]}
            standing={queuedLabel(at, working, stopped)}
            actions={actions}
          />
        ) : (
          <QueuedGroup
            key={card.lines[0].id}
            lines={card.lines}
            standing={queuedLabel(at, working, stopped)}
            actions={actions}
          />
        ),
      )}
    </div>
  );
}

/**
 * Lines from Atelier and other chats that go to the agent as one message,
 * drawn as one card: what is in it by sender, unfolding to each line with
 * its own actions, and deleted together.
 */
function QueuedGroup({ lines, standing, actions }: { lines: QueuedMessage[]; standing: string; actions: Actions }) {
  const [open, setOpen] = useState(false);
  const count = lines.length;
  return (
    <Panel
      inset="sm"
      data-testid="queued-message"
      data-queued-id={lines[0].id}
      className={cn(
        'flex flex-col gap-1.5 border-dashed',
        lines.some((line) => line.id === actions.busyId) && 'opacity-60',
      )}
    >
      <div className="flex items-start gap-2">
        <div className="min-w-0 flex-1">
          <p
            data-testid="queued-message-standing"
            className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground"
          >
            {standing}
          </p>
          <p data-testid="queued-message-text" className="line-clamp-2 whitespace-pre-wrap break-words text-sm">
            {combinedLabel(lines)}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <Tooltip label={open ? 'Hide messages' : 'Show messages'}>
            <Button
              variant="ghost"
              mode="icon"
              size="sm"
              aria-label={`${open ? 'Hide' : 'Show'} the ${count} messages`}
              aria-expanded={open}
              data-testid="queued-group-toggle"
              radius="full"
              onClick={() => setOpen((was) => !was)}
            >
              <ChevronDown className={cn('h-4 w-4 transition-transform', open && 'rotate-180')} />
            </Button>
          </Tooltip>
          <Tooltip label="Delete all">
            <Button
              variant="ghost"
              mode="icon"
              size="sm"
              aria-label={`Delete the ${count} messages`}
              data-testid="queued-group-drop"
              radius="full"
              disabled={actions.busyId !== null}
              onClick={() => lines.forEach((line) => actions.onDrop(line))}
            >
              <X className="h-4 w-4" />
            </Button>
          </Tooltip>
        </div>
      </div>
      {open && (
        <div className="flex flex-col gap-1 border-t border-dashed pt-1.5">
          {lines.map((line) => (
            <QueuedRow key={line.id} message={line} actions={actions} part />
          ))}
        </div>
      )}
    </Panel>
  );
}

/** One waiting line with its three actions: a card of its own, or a line
 *  inside a group (`part`), which has no standing of its own. */
function QueuedRow({
  message,
  standing,
  actions,
  part = false,
}: {
  message: QueuedMessage;
  standing?: string;
  actions: Actions;
  part?: boolean;
}) {
  const { onPush, onEdit, onDrop, busyId } = actions;
  const Shell = part ? 'div' : Panel;
  const row = useArrival('queued', message.id);
  return (
    <Shell
      ref={row}
      {...(part ? {} : { inset: 'sm' as const })}
      data-testid={part ? 'queued-message-part' : 'queued-message'}
      data-queued-id={message.id}
      className={cn(
        // Dashed, because it is the only panel on this screen showing
        // something that has not been sent yet.
        'flex items-start gap-2',
        !part && 'border-dashed',
        busyId === message.id && 'opacity-60',
      )}
    >
      <div className="min-w-0 flex-1">
        {standing && (
          <p
            data-testid="queued-message-standing"
            className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground"
          >
            {standing}
          </p>
        )}
        {/* Two lines of it, whatever was written: the queue is a reminder
                of what is waiting, and the whole of a long message belongs in
                the box it goes back to when it is edited. A line Atelier sent
                on its own is shown by its label, as the chat shows it once
                sent: its text is mostly blocks meant for the agent. */}
        <p data-testid="queued-message-text" className="line-clamp-2 whitespace-pre-wrap break-words text-sm">
          {message.from?.label || message.text}
        </p>
        {message.images.length > 0 && (
          <p className="text-xs text-muted-foreground">
            {message.images.length} attachment
            {message.images.length === 1 ? '' : 's'}
          </p>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-1">
        <Tooltip label="Send now">
          <Button
            variant="ghost"
            mode="icon"
            size="sm"
            aria-label="Send now"
            data-testid="queued-message-push"
            radius="full"
            disabled={busyId !== null}
            onClick={() => onPush(message)}
          >
            <ArrowUp className="h-4 w-4" />
          </Button>
        </Tooltip>
        <Tooltip label="Edit message">
          <Button
            variant="ghost"
            mode="icon"
            size="sm"
            aria-label="Edit queued message"
            data-testid="queued-message-edit"
            radius="full"
            disabled={busyId !== null}
            onClick={() => onEdit(message)}
          >
            <Pencil className="h-4 w-4" />
          </Button>
        </Tooltip>
        <Tooltip label="Delete">
          <Button
            variant="ghost"
            mode="icon"
            size="sm"
            aria-label="Delete queued message"
            data-testid="queued-message-drop"
            radius="full"
            disabled={busyId !== null}
            onClick={() => onDrop(message)}
          >
            <X className="h-4 w-4" />
          </Button>
        </Tooltip>
      </div>
    </Shell>
  );
}
