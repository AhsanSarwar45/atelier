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
 * app's, and the same row is drawn for Claude, for Codex and for a local
 * model.
 */
'use client';

import { ArrowUp, Pencil, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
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
  return (
    <div
      data-testid="queued-messages"
      className="mx-auto mb-2 flex w-full max-w-[110ch] flex-col gap-1.5 px-4"
    >
      {messages.map((message, at) => (
        <Panel
          key={message.id}
          inset="sm"
          data-testid="queued-message"
          data-queued-id={message.id}
          className={cn(
            // Dashed, because it is the only panel on this screen showing
            // something that has not been sent yet.
            'flex items-start gap-2 border-dashed',
            busyId === message.id && 'opacity-60',
          )}
        >
          <div className="min-w-0 flex-1">
            <p
              data-testid="queued-message-standing"
              className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground"
            >
              {queuedLabel(at, working, stopped)}
            </p>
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
                {message.images.length} attachment{message.images.length === 1 ? '' : 's'}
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
        </Panel>
      ))}
    </div>
  );
}
