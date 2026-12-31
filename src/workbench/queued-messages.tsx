/**
 * The queued messages for a chat.
 *
 * A queued message is not part of the conversation and is deliberately not
 * rendered as one: it sits between the transcript and the message input, so it
 * stays visible while the agent works rather than scrolling away with the
 * response it is queued behind. Each one has three actions (send now, edit,
 * delete), because a queue you cannot change is worse than no queue at all
 * (bw-r54j.5). Clicking one opens it in full, with its attachments.
 *
 * Nothing in here knows which provider the chat runs on. The queue is the
 * app's, and the same row is drawn for every provider.
 */
'use client';

import { useCallback, useEffect, useId, useRef, useState } from 'react';

import { ArrowUp, ChevronDown, Pencil, X } from 'lucide-react';

import type { Mentions } from '@/components/markdown-body';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent } from '@/components/ui/collapsible';
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Panel } from '@/components/ui/panel';
import { Tooltip } from '@/components/ui/tooltip';
import { useShutOnNavigation } from '@/hooks/use-shut-on-navigation';
import { cn } from '@/lib/utils';
import { AttachmentGrid } from '@/workbench/attachment-grid';
import { automatedBody } from '@/workbench/automated-body';
import { useArrival } from '@/workbench/chat-motion';
import type { OnLook, QueuedMessage } from '@/workbench/protocol';
import { RichMessageContent } from '@/workbench/transcript-rows';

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
  /** Open the message in full. */
  onOpen: (message: QueuedMessage) => void;
  busyId: string | null;
};

const NO_MENTIONS: Mentions = { split: (text) => [{ kind: 'text', text }] };
const NO_VIEWER: OnLook = () => {};

export function QueuedMessages({
  messages,
  working,
  stopped = false,
  onPush,
  onEdit,
  onDrop,
  busyId,
  mentions = NO_MENTIONS,
  onLook = NO_VIEWER,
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
  /** How references in a message are drawn, as in the transcript. */
  mentions?: Mentions;
  /** Open an attachment full size. */
  onLook?: OnLook;
}) {
  const [openId, setOpenId] = useState<string | null>(null);
  const opened = messages.find((message) => message.id === openId) ?? null;
  // A message sent while it is open leaves the queue. Forget it, so it does
  // not open again by itself if sending fails and it returns.
  const left = openId !== null && opened === null;
  useEffect(() => {
    if (left) setOpenId(null);
  }, [left]);
  const close = useCallback(() => setOpenId(null), []);
  const actions = { onPush, onEdit, onDrop, busyId, onOpen: (message: QueuedMessage) => setOpenId(message.id) };
  const cards = queuedCards(messages);
  const openedAt = opened ? cards.findIndex((card) => card.lines.includes(opened)) : -1;
  return (
    <>
    {messages.length > 0 && <div data-testid="queued-messages" className="mx-auto mb-2 flex w-full max-w-[110ch] flex-col gap-1.5 px-4">
      {cards.map((card, at) =>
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
    </div>}
    <QueuedMessageDialog
      message={opened}
      standing={opened ? queuedLabel(openedAt, working, stopped) : ''}
      actions={actions}
      mentions={mentions}
      onLook={onLook}
      onClose={close}
    />
    </>
  );
}

/**
 * One queued message in full: its text as the transcript will draw it, its
 * attachments, and the row's actions. A centred dialog on a wide screen and a
 * bottom sheet on a phone. Only the message scrolls, so the actions stay on
 * screen however long it is.
 */
function QueuedMessageDialog({
  message,
  standing,
  actions,
  mentions,
  onLook,
  onClose,
}: {
  message: QueuedMessage | null;
  standing: string;
  actions: Actions;
  mentions: Mentions;
  onLook: OnLook;
  onClose: () => void;
}) {
  // The dialog is still drawn while it animates out, after its message closed.
  const last = useRef({ message, standing });
  if (message) last.current = { message, standing };
  const shown = last.current;
  const content = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLElement | null>(null);
  const editing = useRef(false);
  const busy = actions.busyId !== null;
  const act = (action: (message: QueuedMessage) => void) => () => {
    if (!message) return;
    onClose();
    action(message);
  };
  return (
    <Dialog open={message !== null} onOpenChange={(open) => { if (!open) onClose(); }}>
      {shown.message && (
        <DialogContent
          ref={content}
          shape="sheet"
          aria-describedby={undefined}
          data-testid="queued-message-dialog"
          className="flex max-h-[85dvh] flex-col gap-0 overflow-hidden p-0 outline-none sm:max-w-2xl"
          onOpenAutoFocus={(event) => {
            // The dialog itself, not its first control: a focused thumbnail
            // would show its tooltip before anything was pressed.
            event.preventDefault();
            editing.current = false;
            trigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
            content.current?.focus();
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            // Edit moves focus to the message input; do not take it back.
            if (!editing.current) trigger.current?.focus();
          }}
        >
          <DialogHeader className="shrink-0 border-b px-4 py-3 pr-12 text-left sm:px-6">
            <DialogTitle className="text-base">Queued message</DialogTitle>
            <p className="break-words text-xs text-muted-foreground">
              {[shown.standing, shown.message.from?.label].filter(Boolean).join(' · ')}
            </p>
          </DialogHeader>
          <div
            data-testid="queued-message-full"
            className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-4 text-sm leading-relaxed [overflow-wrap:anywhere] sm:px-6"
          >
            <QueuedMessageBody message={shown.message} mentions={mentions} onLook={onLook} onNavigate={onClose} />
          </div>
          <DialogFooter className="shrink-0 flex-row gap-2 border-t px-4 pt-3 sm:px-6 sm:pb-3">
            <Button
              variant="ghost"
              className="flex-1 sm:mr-auto sm:flex-none"
              disabled={busy}
              onClick={act(actions.onDrop)}
            >
              <X /> Delete
            </Button>
            <Button
              variant="outline"
              className="flex-1 sm:flex-none"
              disabled={busy}
              onClick={act((queued) => {
                editing.current = true;
                actions.onEdit(queued);
              })}
            >
              <Pencil /> Edit
            </Button>
            <Button className="flex-1 sm:flex-none" disabled={busy} onClick={act(actions.onPush)}>
              <ArrowUp /> Send now
            </Button>
          </DialogFooter>
        </DialogContent>
      )}
    </Dialog>
  );
}

/** The message drawn as the transcript draws it once sent, without its box. */
function QueuedMessageBody({
  message,
  mentions,
  onLook,
  onNavigate,
}: {
  message: QueuedMessage;
  mentions: Mentions;
  onLook: OnLook;
  /** A link in the message was followed. */
  onNavigate: () => void;
}) {
  useShutOnNavigation(onNavigate);
  const { from, images } = message;
  // Text for the agent only is left out, as it is from the sent message.
  const text = from ? automatedBody(message.text, from.label).text || from.label : message.text;
  return (
    <RichMessageContent
      item={{ kind: 'message', id: message.id, role: 'user', text, images, done: true, parentId: null }}
      mentions={mentions}
      onLook={onLook}
      box=""
      head={images.length > 0 ? <AttachmentGrid key="files" files={images} onLook={onLook} /> : null}
    />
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
    <Collapsible asChild open={open} onOpenChange={setOpen}>
    <Panel
      inset="sm"
      data-testid="queued-message"
      data-queued-id={lines[0].id}
      className={cn(
        'flex flex-col border-dashed',
        lines.some((line) => line.id === actions.busyId) && 'opacity-60',
      )}
    >
      <div className="flex items-start gap-2">
        {/* The chevron is the control for a keyboard; the text is a larger
            target for the same thing. */}
        <div className="min-w-0 flex-1 cursor-pointer" onClick={() => setOpen((was) => !was)}>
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
      <CollapsibleContent>
        <div className="mt-1.5 flex flex-col gap-1 border-t border-dashed pt-1.5">
          {lines.map((line) => (
            <QueuedRow key={line.id} message={line} actions={actions} part />
          ))}
        </div>
      </CollapsibleContent>
    </Panel>
    </Collapsible>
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
  const { onPush, onEdit, onDrop, onOpen, busyId } = actions;
  const summary = useId();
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
        'relative flex items-start gap-2 transition-colors hover:bg-accent/50',
        part && 'items-center rounded-md',
        !part && 'border-dashed',
        busyId === message.id && 'opacity-60',
      )}
    >
      {/* Its hit area is the whole row; the actions sit above it. */}
      <Button
        variant="foreground"
        size="none"
        aria-label="Show full message"
        aria-describedby={summary}
        aria-haspopup="dialog"
        data-testid="queued-message-open"
        className="min-w-0 flex-1 flex-col items-stretch justify-start whitespace-normal rounded-sm text-left font-normal after:absolute after:inset-0"
        onClick={() => onOpen(message)}
      >
        {standing && (
          <span
            data-testid="queued-message-standing"
            className="text-[11px] font-medium uppercase tracking-wide text-muted-foreground"
          >
            {standing}
          </span>
        )}
        {/* Two lines of it, whatever was written: the row is a reminder of
            what is queued, and clicking it shows the rest. A line Atelier sent
            on its own is shown by its label, as the chat shows it once sent:
            its text is mostly blocks meant for the agent. */}
        <span id={summary} data-testid="queued-message-text" className="line-clamp-2 whitespace-pre-wrap break-words text-sm">
          {message.from?.label || message.text}
        </span>
        {message.images.length > 0 && (
          <span className="text-xs text-muted-foreground">
            {message.images.length} attachment
            {message.images.length === 1 ? '' : 's'}
          </span>
        )}
      </Button>
      <div className="relative z-10 flex shrink-0 items-center gap-1">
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
